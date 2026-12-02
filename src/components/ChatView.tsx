import { Fragment, memo, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { writeText } from "@tauri-apps/plugin-clipboard-manager";
import {
  AlertTriangle,
  Archive,
  Eraser,
  Minimize2,
  ArchiveRestore,
  ArrowDown,
  Check,
  CheckCheck,
  CircleHelp,
  CircleSlash,
  ChevronDown,
  ChevronLeft,
  Clock,
  ChevronRight,
  FileText,
  ListOrdered,
  Loader2,
  Mic,
  PauseCircle,
  Pin,
  PinOff,
  Reply,
  Settings2,
  SlidersHorizontal,
  Smartphone,
  Star,
  SquareTerminal,
  Tag as TagIcon,
  X,
} from "lucide-react";
import { tryCopy } from "../clipboard";
import {
  api,
  filterActive,
  isFinished,
  isUnread,
  NO_FILTER,
  phoneReply,
  quoteExcerpt,
  quoteLabel,
  READ_EVENT,
  splitQuote,
  type AttMeta,
  type ChatPage,
  type OutboxItem,
  type OutlineRow,
  type Quote,
  type QuotePart,
  type TagFilter,
  type QuoteTarget,
  type MustClosed,
  type MustItem,
  type MustSession,
  type PromptItem,
  type ReplyRow,
  type SentPrompt,
  type ToastFn,
  type Turn,
  type VoiceNote,
} from "../api";
import { placeNotes, voiceRefCount } from "../voice";
import { VoiceCard } from "./VoiceCard";
import { clock, dayKey, dayParts, daysLeft, duration, fullTime, modelName, numeral, statusView, toolName, usd } from "../format";
import { DRAG_HINT, kbd } from "../keys";
import { AttStrip, Lightbox } from "./Attachments";
import { Composer } from "./Composer";
import { AttentionBadge, CostLine, DecisionBlock, DetailSections, frontOf, ProcessBlock, RawResponse, rawNeeded, ResultBlock, ResultSummary, UnderstandingLine } from "./TurnCard";
import { attentionOf, decisionFor, processSummary, promptOf, understandingOf, type Decision } from "../turncard";
import { AnswerForm, AnswerSent } from "./PromptCards";
import { MustBand, MustDock, MustFlag } from "./MustAnswer";
import { armActivationGuard, mustFocusTarget, shapeOf, textFormOf, turnFlag, type MustShape } from "../must";
import { responseView, type ResponseView } from "../digest";
import { MoreMenu, type MenuEntry } from "./Menu";
import { ClearConfirm, SlashBar, useSlash } from "./Slash";
import { SessionCtlDialog } from "./SessionCtl";
import { cmdTitle } from "../slash";
import { ErrorBoundary } from "./ErrorBoundary";
import { keepIfSame, keepSameTurns, sameJson } from "../same";
import { Outline, outlineTitle } from "./Outline";
import { TagBar } from "./TagBar";
import { TagBadges, TagPicker } from "./TagUi";
import { useTags } from "../tags";
import { quiet } from "../quiet";
import { ContextMeter } from "./ContextMeter";
import { GitButton } from "./GitPanel";
import { StopButton, useStopMarks } from "./StopButton";
import { applyStops, stopTarget, stoppedAt } from "../turnStop";
import { STOP_TEXT } from "../uiText";
import { chatCache } from "../chatCache";
import { SubagentPill } from "./SubagentPill";
import { CtlChips, useCtlView } from "./CtlChips";
import { useTerminalOpen } from "./TerminalOpen";

interface Props {
  sessionId: string;
  refreshKey: number;
  openTurnId: number | null;
  onOpenTurn: (id: number) => void;
  onRead: () => void;
  /** 이 세션(또는 모든 세션) 모두 읽음 — 되돌리기 알림은 App 이 띄운다 */
  onReadAll: (sessionId: string | null, label: string) => Promise<void>;
  toast: ToastFn;
  /** 세션이 기록에서 지워졌다(폰에서 지운 경우 등) — 대화를 닫는다 */
  onGone: () => void;
  /** 태그 관리 창을 연다 */
  onManageTags: () => void;
  /** 이 세션에서 앱이 답할 수 있는 훅 요청(허용 확인·질문 도구) */
  prompts: PromptItem[];
  onPromptsChanged: () => void;
  /** 목록·띠에서 고른 반드시 답해야 할 항목 — 입력창 위 칸에서 펼쳐 보인다(n 은 같은 항목을 다시 고를 때 바뀐다) */
  mustFocus?: { key: string; n: number } | null;
  /** 반드시 답해야 할 사항이 바뀌었다(답함·답하지 않기) — 목록 요약을 다시 받는다 */
  onMustChanged?: () => void;
  /** 다른 세션 화면으로(대화 비우기 뒤 새 대화 열기) */
  onOpenSession?: (sid: string) => void;
  /** 고른 다른 세션을 받는 동안 이 화면을 붙들고 있다(깜빡임 막기) — 입력·누름을 막는다(`chatCache.ts`) */
  holding?: boolean;
}

/** 훅 요청 목록에는 있는데 아직 "반드시 답해야 할" 목록에 안 들어온 대기 요청(두 조회의 시차) — 같은 모양으로 채운다 */
function withWaitingPrompts(items: MustItem[], prompts: PromptItem[]): MustItem[] {
  const have = new Set(items.map((i) => i.prompt_id).filter(Boolean));
  const extra: MustItem[] = prompts
    .filter((p) => p.state === "waiting" && !have.has(p.id))
    .map((p) => ({
      key: `p:${p.id}`,
      kind: p.kind,
      session_id: p.session_id,
      session_name: p.session_name,
      turn_id: null,
      seq: null,
      prompt_id: p.id,
      since: p.created_at,
      summary: p.kind === "allow" ? `${p.tool_name ?? "도구"} 실행 허용` : `질문 ${Math.max(1, p.questions.length)}개`,
      latest: true,
      sending: false,
      archived: false,
      live: true,
    }));
  return extra.length ? [...items, ...extra] : items;
}

/** 요청 목록을 열어 둔 채로 두는지 — 이 PC 화면 설정일 뿐이라 브라우저 저장소에 */
const TOC_KEY = "ai-inbox.toc";
const tocSaved = () => {
  try {
    return localStorage.getItem(TOC_KEY) === "1";
  } catch {
    return false;
  }
};

/** 대화 위 태그 칩 줄을 켜 두는지 — 이 PC 화면 설정 */
const TAGBAR_KEY = "ai-inbox.tagbar";
const savedFlag = (k: string) => {
  try {
    return localStorage.getItem(k) === "1";
  } catch {
    return false;
  }
};
const saveFlag = (k: string, on: boolean) => {
  try {
    localStorage.setItem(k, on ? "1" : "0");
  } catch {
    /* 저장 못 해도 이번 창에서는 그대로 */
  }
};

const LIVE_LABEL: Record<string, string> = { busy: "작업 중", idle: "입력 대기", waiting: "승인 대기" };

const SHELL_LABEL: Record<string, string> = { powershell: "PowerShell", cmd: "명령 프롬프트(cmd)", bash: "Git Bash" };

/** Windows: 셸마다 문법이 달라 이어가기 명령을 셸별로 골라 복사한다 */
function ShellMenu({ x, y, items, onPick, onClose }: { x: number; y: number; items: { shell: string; command: string }[]; onPick: (command: string) => void; onClose: () => void }) {
  const ref = useRef<HTMLDivElement>(null);
  const [pos, setPos] = useState({ x, y });
  useEffect(() => {
    const el = ref.current;
    if (el) {
      const r = el.getBoundingClientRect();
      setPos({ x: Math.max(8, Math.min(x, window.innerWidth - r.width - 8)), y: Math.min(y, window.innerHeight - r.height - 8) });
    }
    const close = (e: Event) => {
      if (e instanceof KeyboardEvent && e.key !== "Escape") return;
      if (e.type === "mousedown" && ref.current?.contains(e.target as Node)) return;
      onClose();
    };
    window.addEventListener("mousedown", close);
    window.addEventListener("keydown", close);
    window.addEventListener("blur", close);
    window.addEventListener("resize", close);
    return () => {
      window.removeEventListener("mousedown", close);
      window.removeEventListener("keydown", close);
      window.removeEventListener("blur", close);
      window.removeEventListener("resize", close);
    };
  }, [x, y, onClose]);
  return (
    <div ref={ref} className="ctx-menu" role="menu" data-tauri-drag-region="false" style={{ left: pos.x, top: pos.y }} onContextMenu={(e) => e.preventDefault()}>
      {items.map((it) => (
        <button
          key={it.shell}
          role="menuitem"
          title={it.command}
          onClick={() => {
            onPick(it.command);
            onClose();
          }}
        >
          <SquareTerminal size={14} /> {SHELL_LABEL[it.shell] ?? it.shell}
        </button>
      ))}
    </div>
  );
}

/** 클립보드 복사가 실패했을 때(다른 프로그램이 클립보드를 잡고 있음 등) — 명령을 직접 선택해 복사하게 보여 준다 */
function CopyFallback({ text, onClose }: { text: string; onClose: () => void }) {
  const ref = useRef<HTMLTextAreaElement>(null);
  useEffect(() => {
    ref.current?.focus();
    ref.current?.select();
    const esc = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    window.addEventListener("keydown", esc);
    return () => window.removeEventListener("keydown", esc);
  }, [onClose]);
  return (
    <div className="modal-back" role="dialog" aria-modal="true" data-tauri-drag-region="false" onClick={onClose}>
      <div className="modal copy-fallback" onClick={(e) => e.stopPropagation()}>
        <header className="modal-head">
          <h2>복사하지 못했습니다</h2>
          <button className="icon-btn" onClick={onClose} title="닫기">
            <X size={18} />
          </button>
        </header>
        <p className="set-note">다른 프로그램이 클립보드를 쓰고 있어 복사하지 못했습니다. 아래 명령을 직접 복사해 붙여 넣으세요 — 전체가 선택돼 있습니다.</p>
        <textarea ref={ref} className="copy-fallback-text" readOnly spellCheck={false} rows={3} value={text} onFocus={(e) => e.currentTarget.select()} />
      </div>
    </div>
  );
}

/** 새로 받은 요청들 중 내용이 그대로인 것은 앞의 객체를 그대로 쓴다 — 말풍선(memo)이 바뀐 것만 다시 그리게.
 *  대화는 수집기가 알릴 때마다(작업 중이면 1.5초마다) 통째로 다시 받는다. 비교는 `same.ts sameTurn`
 *  (자주 바뀌는 칸으로 먼저 가르고, 같을 때만 문자열을 만들지 않는 구조 비교 — 판정은 전문 JSON 비교와 같다) */
const keepSame = (prev: Turn[], next: Turn[]): Turn[] => keepSameTurns(prev, next);

export function ChatView({ sessionId, refreshKey, openTurnId, onOpenTurn, onRead, onReadAll, toast, onGone, onManageTags, prompts, onPromptsChanged, mustFocus, onMustChanged, onOpenSession, holding }: Props) {
  // 최근 본 세션이면 기억한 첫 페이지부터 그린다(세션 열쇠가 맞을 때만 — chatCache.get) · 새로 받으면 바꾼다
  const [page, setPage] = useState<ChatPage | null>(() => chatCache.get(sessionId));
  /** 반드시 답해야 할 사항 — 열린 항목(입력창 위 고정 칸 · 상단 띠)과 닫힌 까닭(카드). 읽음·접기와 무관하게 Rust 가 정한다 */
  const [must, setMust] = useState<MustSession>({ items: [], closed: [] });
  const loadMust = useCallback(() => {
    api
      .mustSession(sessionId)
      .then((m) => setMust(keepIfSame(m)))
      .catch(quiet("세션의 반드시 답할 것"));
  }, [sessionId]);
  const [mustFocusKey, setMustFocusKey] = useState<string | null>(null);
  const [older, setOlder] = useState<Turn[]>([]);
  const olderRef = useRef(older);
  olderRef.current = older;
  const [hasMoreOlder, setHasMoreOlder] = useState(() => chatCache.get(sessionId)?.has_more ?? false);
  const [pending, setPending] = useState<ReplyRow[]>([]);
  const [outbox, setOutbox] = useState<OutboxItem[]>([]);
  /** 폰에서 받은 음성 대화 받아쓰기(0.13.0 — 이 PC 에만 저장) */
  const [voice, setVoice] = useState<VoiceNote[]>([]);
  /** 보낸 설문·선택 답(요청별 최신) — 그 결과 카드에 입력 대신 전달 상태가 보인다 */
  const [sent, setSent] = useState<SentPrompt[]>([]);
  /** 아직 받아 오지 않은 이전 요청 중 안 읽은 것 — 대화를 받을 때마다 잰다 */
  const [restUnread, setRestUnread] = useState(0);
  const [seed, setSeed] = useState<{ text: string; atts: AttMeta[]; n: number; prepend?: boolean } | null>(null);
  // ── 태그로 거르기 — 고른 태그가 붙은 요청만(서버가 골라 준다) ──
  const [filter, setFilter] = useState<TagFilter>(NO_FILTER);
  const filterOn = filterActive(filter);
  const filterKey = JSON.stringify(filter);
  const [filtered, setFiltered] = useState<Turn[] | null>(null);
  const filterRef = useRef(filter);
  filterRef.current = filter;
  const filteredRef = useRef(filtered);
  filteredRef.current = filtered;
  const [tagTick, setTagTick] = useState(0);
  const tagsSnap = useTags();
  const [picker, setPicker] = useState<{ id: number; anchor: DOMRect } | null>(null);
  const lastFilterKey = useRef(filterKey);
  // 메신저식 답장 — 한 세션에서 여러 작업이 돌 때 어느 요청·결과를 두고 하는 말인지
  const [quote, setQuote] = useState<QuoteTarget | null>(null);
  useEffect(() => setQuote(null), [sessionId]);
  const reply = useCallback((t: Turn, part: QuotePart) => {
    setQuote({ turn: t.id, seq: t.seq, part, text: quoteExcerpt(t, part) });
  }, []);
  const jumpToSeq = useCallback((seq: number) => {
    const t = turnsRef.current.find((x) => x.seq === seq);
    const el = t && scroller.current?.querySelector(`[data-turn="${t.id}"]`);
    if (el) el.scrollIntoView({ block: "center", behavior: "smooth" });
    else if (t && filterActive(filterRef.current)) {
      // 태그로 거른 화면에 없는 요청 — 거르기를 풀고 그 자리로
      setFilter(NO_FILTER);
      jumpTo.current = t.id;
      setJumpTick((n) => n + 1);
    }
  }, []);
  const [viewer, setViewer] = useState<{ ids: string[]; index: number } | null>(null);
  const openImages = useCallback((ids: string[], index: number) => setViewer({ ids, index }), []);
  const scroller = useRef<HTMLDivElement>(null);
  const firstLoad = useRef(true);
  const nearBottom = useRef(true);
  const readQueue = useRef(new Set<number>());
  // 부모가 새로 만든 함수로 load 가 다시 만들어지면 대화가 처음부터 다시 그려진다 — 값만 ref 로 따라간다
  const onGoneRef = useRef(onGone);
  onGoneRef.current = onGone;

  /** 태그 칩 줄 — 기본은 숨김(더보기 › 태그로 거르기). 거르는 중이면 늘 보인다 */
  const [tagBarOpen, setTagBarOpen] = useState(() => savedFlag(TAGBAR_KEY));
  useEffect(() => saveFlag(TAGBAR_KEY, tagBarOpen), [tagBarOpen]);
  const tagBarOn = tagBarOpen || filterOn;

  // ── 요청 목록(목차) · 하나씩 보기 ──
  const [tocOpen, setTocOpen] = useState(tocSaved);
  const [shellMenu, setShellMenu] = useState<{ x: number; y: number } | null>(null);
  /** 세션 설정(모드·모델·effort — `SessionCtl.tsx`) 창 */
  const [ctlOpen, setCtlOpen] = useState(false);
  /** 입력칸 옆 모드·모델·effort 칩 — 열 때 · 실행 상태가 바뀔 때 · 설정 창을 닫을 때만 받는다 */
  const ctlView = useCtlView(sessionId, page?.session.live_status, ctlOpen);
  /** 세션 명령 — 대화 압축·비우기(세션 메뉴 · 입력창 `/` 목록 · 상태 띠) */
  const slash = useSlash(sessionId, toast);
  const closeShellMenu = useCallback(() => setShellMenu(null), []);
  // 이어가기 명령 복사가 실패하면 명령을 직접 보여 준다(조용히 실패하면 복사된 줄 알고 붙여 넣는다)
  const [copyFail, setCopyFail] = useState<string | null>(null);
  const closeCopyFail = useCallback(() => setCopyFail(null), []);
  const copyCommand = useCallback(
    async (command: string, done: string) => {
      if (await tryCopy(command, writeText)) toast(done);
      else setCopyFail(command);
    },
    [toast],
  );
  const [outline, setOutline] = useState<OutlineRow[] | null>(null);
  /** 하나씩 보기: 이 요청의 대화만 그린다 */
  const [single, setSingle] = useState(false);
  const [focusId, setFocusId] = useState<number | null>(null);
  /** 이어 보기에서 지금 화면 위쪽에 있는 요청 */
  const [currentId, setCurrentId] = useState<number | null>(null);
  const [flashId, setFlashId] = useState<number | null>(null);
  /** 목차에서 고른 요청 — 대화에 받아 온 뒤 그 자리로 스크롤한다 */
  const jumpTo = useRef<number | null>(null);
  const [jumpTick, setJumpTick] = useState(0);
  const outlineRef = useRef<OutlineRow[] | null>(null);
  outlineRef.current = outline;
  const needOutline = tocOpen || single;
  const needOutlineRef = useRef(needOutline);
  needOutlineRef.current = needOutline;

  /** 목차는 가벼운 조회(요청 앞부분만) — 바뀐 게 없으면 그대로 둬 다시 그리지 않는다 */
  const loadOutline = useCallback(() => {
    api
      .sessionOutline(sessionId)
      .then((rows) => setOutline((prev) => (prev && sameJson(prev, rows) ? prev : rows)))
      .catch(() => setOutline([]));
  }, [sessionId]);

  const load = useCallback(async () => {
    let p: ChatPage;
    try {
      // 미리 받기(세션 전환)와 같은 요청을 나눈다 · 받은 첫 페이지는 다음 전환을 위해 기억된다
      p = await chatCache.fetch(sessionId, (id) => api.getChat(id));
    } catch (e) {
      // 세션 행이 없다 = 기록에서 지웠다(폰에서 지운 경우 포함)
      if (String(e).includes("no rows")) {
        chatCache.forget(sessionId);
        onGoneRef.current();
      }
      return;
    }
    if (p.session.id !== sessionId) return; // 열쇠 검사 — 다른 세션 페이지는 그리지 않는다
    setPage((prev) => (prev && prev.session.id === p.session.id ? { ...p, turns: keepSame(prev.turns, p.turns) } : p));
    const recent = new Set(p.turns.map((t) => t.id));
    const loaded = p.turns.filter(isUnread).length + olderRef.current.filter((t) => !recent.has(t.id) && isUnread(t)).length;
    setRestUnread(Math.max(0, p.session.unread - loaded));
    api.conotiPending(sessionId).then(setPending).catch(() => setPending([]));
    api.sessionOutbox(sessionId).then(setOutbox).catch(() => setOutbox([]));
    api
      .voiceNotes(sessionId)
      .then((v) => setVoice(keepIfSame(v)))
      .catch(() => setVoice([]));
    api.promptSent(sessionId).then(setSent).catch(() => setSent([]));
    loadMust();
    setHasMoreOlder((prev) => (firstLoad.current ? p.has_more : prev));
    if (needOutlineRef.current) loadOutline();
  }, [sessionId, loadOutline, loadMust]);

  // 훅 요청이 바뀌면(받음·답함·끝남) 반드시 답해야 할 사항도 다시 — 부모가 그릴 때마다 새 배열을 넘기므로 내용 열쇠로만 본다
  const promptsKey = prompts.map((p) => `${p.id}:${p.state}`).join(",");
  const promptsRef = useRef(prompts);
  promptsRef.current = prompts;
  useEffect(() => {
    loadMust();
  }, [promptsKey, loadMust]);

  useEffect(() => {
    firstLoad.current = true;
    // 비우지 않고 기억한 페이지(없으면 빈 화면) — 새로 받은 페이지가 오면 처음 연 것처럼 자리를 다시 잡는다
    const cached = chatCache.get(sessionId);
    setPage(cached);
    setHasMoreOlder(cached?.has_more ?? false);
    setOlder([]);
    setVoice([]);
    setOutline(null);
    setSingle(false);
    setFocusId(null);
    setCurrentId(null);
    setFilter(NO_FILTER);
    setFiltered(null);
    setPicker(null);
    load();
  }, [sessionId, load]);

  // 태그로 거른 요청 — 대화가 바뀌거나 태그가 바뀔 때마다 다시 받는다(서버가 고른다: 안 받아 둔 이전 요청 포함, 최대 500)
  useEffect(() => {
    if (!filterOn) {
      setFiltered(null);
      return;
    }
    let dead = false;
    api
      .getChatTagged(sessionId, filterRef.current, undefined, 500)
      .then((p) => {
        if (dead) return;
        setFiltered((prev) => keepSame(prev ?? [], p.turns));
      })
      .catch(quiet("태그로 거른 요청"));
    return () => {
      dead = true;
    };
  }, [sessionId, filterOn, filterKey, refreshKey, tagsSnap.ov, tagTick]);
  // 거르기를 바꾸거나 풀면 가장 최근 요청으로
  useEffect(() => {
    if (lastFilterKey.current === filterKey) return;
    lastFilterKey.current = filterKey;
    toBottom();
  }, [filterKey, filtered]); // eslint-disable-line react-hooks/exhaustive-deps

  /** 태그를 고친 뒤 — 받아 둔 요청(최근·이전)의 태그와 거른 목록을 새로 */
  const refreshTags = useCallback(async () => {
    await load();
    const old = olderRef.current;
    if (old.length) {
      try {
        const p = await api.getChat(sessionId, old[old.length - 1].seq + 1, old.length);
        setOlder(p.turns);
      } catch {
        /* 다음 갱신에서 */
      }
    }
    setTagTick((n) => n + 1);
  }, [load, sessionId]);

  useEffect(() => {
    if (needOutline) loadOutline();
  }, [needOutline, loadOutline]);

  useEffect(() => {
    try {
      localStorage.setItem(TOC_KEY, tocOpen ? "1" : "0");
    } catch {
      /* 저장 못 해도 이번 창에서는 그대로 */
    }
  }, [tocOpen]);

  useEffect(() => {
    if (!firstLoad.current) load();
  }, [refreshKey, load]);

  // 앱의 멈춤 단추로 멈춘 요청은 "중단됨"으로(turnStop.ts — 화면 표시만)
  const stopMarks = useStopMarks(sessionId, refreshKey);
  const turns = useMemo(() => {
    const recent = page?.turns ?? [];
    const seen = new Set(recent.map((t) => t.id));
    return applyStops([...older.filter((t) => !seen.has(t.id)), ...recent], stopMarks);
  }, [page, older, stopMarks]);
  const turnsRef = useRef<Turn[]>([]);
  turnsRef.current = turns;


  /** 받아 둔 요청들의 읽음을 한꺼번에 바꾼다 — at 이 null 이면 안 읽음으로 */
  const applyRead = useCallback((ids: number[], at: string | null) => {
    if (!ids.length) return;
    const set = new Set(ids);
    const mark = (list: Turn[]) => {
      let hit = false;
      const out = list.map((t) => {
        if (!set.has(t.id) || (at ? t.read_at : !t.read_at)) return t;
        hit = true;
        return { ...t, read_at: at };
      });
      return hit ? out : list;
    };
    setPage((p) => (p ? { ...p, turns: mark(p.turns) } : p));
    setOlder((o) => mark(o));
    setFiltered((f) => (f ? mark(f) : f));
    setOutline((rows) => {
      if (!rows) return rows;
      let hit = false;
      const out = rows.map((r) => {
        if (!set.has(r.id) || r.unread === !at) return r;
        hit = true;
        return { ...r, unread: !at };
      });
      return hit ? out : rows;
    });
  }, []);

  // 다른 곳(목록의 모두 읽음 · 되돌리기)에서 바뀐 읽음을 받아 둔 요청에 반영
  useEffect(() => {
    const on = (e: Event) => {
      const d = (e as CustomEvent<{ ids: number[]; at: string | null }>).detail;
      applyRead(d.ids, d.at);
    };
    window.addEventListener(READ_EVENT, on);
    return () => window.removeEventListener(READ_EVENT, on);
  }, [applyRead]);

  const firstUnread = turns.find(isUnread);
  const unreadCount = turns.filter(isUnread).length;
  const turnById = useMemo(() => new Map(turns.map((t) => [t.id, t])), [turns]);
  /** 목차의 안 읽음 — 대화에 받아 둔 요청이면 그쪽 상태(읽는 즉시 바뀐다)를 따른다 */
  const unreadOf = useCallback(
    (r: OutlineRow) => {
      const t = turnById.get(r.id);
      return t ? isUnread(t) : r.unread;
    },
    [turnById],
  );
  const outlineUnread = outline ? outline.filter(unreadOf).length : 0;
  /** 이 세션 전체(아직 안 받은 이전 요청 포함)의 안 읽음 */
  const sessionUnread = outline ? outlineUnread : unreadCount + restUnread;

  const toBottom = () => {
    nearBottom.current = true;
    requestAnimationFrame(() => {
      const el = scroller.current;
      if (el) el.scrollTop = el.scrollHeight;
    });
  };

  const readAllHere = async () => {
    try {
      await onReadAll(sessionId, page?.session.name ?? "이 세션");
      // 모두 읽음 → 가장 최근 대화로 (되돌리기는 스크롤을 건드리지 않는다)
      toBottom();
    } catch (e) {
      toast(String(e));
    }
  };

  /** 목차의 요청이 대화에 없으면(이전 요청) 그 요청까지 받아 온다 */
  const ensureLoaded = useCallback(
    async (id: number) => {
      if (turnsRef.current.some((t) => t.id === id)) return true;
      const rows = outlineRef.current;
      const target = rows?.find((r) => r.id === id);
      if (!rows || !target) return false;
      let first = turnsRef.current[0];
      const got: Turn[] = [];
      for (let guard = 0; first && target.seq < first.seq && guard < 20; guard++) {
        const before = first.seq;
        const need = rows.filter((r) => r.seq >= target.seq && r.seq < before).length;
        const p = await api.getChat(sessionId, before, Math.min(500, need + 2));
        if (!p.turns.length) break;
        got.unshift(...p.turns);
        setHasMoreOlder(p.has_more);
        first = p.turns[0];
      }
      if (got.length) setOlder((o) => [...got, ...o]);
      return got.some((t) => t.id === id);
    },
    [sessionId],
  );

  const pick = useCallback(
    async (id: number) => {
      // 태그로 거른 화면에 없는 요청을 목차에서 골랐다 — 거르기를 풀고 그 자리로
      if (filterActive(filterRef.current) && !filteredRef.current?.some((t) => t.id === id)) setFilter(NO_FILTER);
      await ensureLoaded(id);
      if (single) {
        setFocusId(id);
      } else {
        jumpTo.current = id;
        setJumpTick((n) => n + 1);
      }
      setCurrentId(id);
    },
    [ensureLoaded, single],
  );

  const setMode = useCallback(
    async (on: boolean) => {
      if (on) {
        const rows = outlineRef.current;
        const list = turnsRef.current;
        const id = currentId ?? rows?.[rows.length - 1]?.id ?? list[list.length - 1]?.id ?? null;
        if (id != null) await ensureLoaded(id);
        setFocusId(id);
        setSingle(true);
      } else {
        setSingle(false);
        if (focusId != null) {
          jumpTo.current = focusId;
          setJumpTick((n) => n + 1);
        }
      }
    },
    [currentId, focusId, ensureLoaded],
  );

  /** 고정 칸의 [대화에서 보기] — 받아 두지 않은 이전 요청이면 목차를 받아 그 요청까지 불러온다 */
  const showTurn = useCallback(
    async (id: number) => {
      if (!turnsRef.current.some((t) => t.id === id) && !outlineRef.current) {
        try {
          const rows = await api.sessionOutline(sessionId);
          outlineRef.current = rows;
          setOutline(rows);
        } catch {
          /* 그대로 */
        }
      }
      await pick(id);
    },
    [pick, sessionId],
  );

  const closeToc = useCallback(() => {
    setTocOpen(false);
    if (single) setMode(false);
  }, [single, setMode]);

  // 하나씩 보기의 앞뒤 요청 — 목차 순서(아직 없으면 받아 둔 대화 순서)
  /** 화면에 그리는 요청 — 태그로 거르면 서버가 골라 준 것, 아니면 받아 둔 전부 */
  const visible = filterOn ? (filtered ?? []) : turns;
  const order: { id: number }[] = filterOn ? visible : (outline ?? turns);
  const focusIndex = focusId != null ? order.findIndex((r) => r.id === focusId) : -1;
  const step = (d: number) => {
    const next = order[focusIndex + d];
    if (next) pick(next.id);
  };
  const shownTurns = useMemo(() => (single && focusId != null ? visible.filter((t) => t.id === focusId) : visible), [single, focusId, visible]);
  // 폰 음성 대화 카드 — 요청 쌍 사이 시각 순(이전 요청을 다 받지 않았으면 받아 둔 가장 오래된 요청보다 앞선 노트는 그리지 않는다).
  // 한 요청 보기·태그 거르기 중에는 숨긴다(보낸 말 대기열과 같은 조건)
  const voiceShown = !single && !filterOn;
  const voicePlace = useMemo(() => placeNotes(turns, voiceShown ? voice : [], !hasMoreOlder), [turns, voice, voiceShown, hasMoreOlder]);
  // 답 카드는 세션의 마지막 요청에만(지난 물음에 답하지 않게) · 보낸 답은 요청마다 최신 하나
  const lastId = turns.length ? turns[turns.length - 1].id : null;
  const sentByTurn = useMemo(() => {
    const m = new Map<number, SentPrompt>();
    for (const x of sent) if (x.turn_id != null && !m.has(x.turn_id)) m.set(x.turn_id, x);
    return m;
  }, [sent]);
  const onAnswered = useCallback(() => {
    nearBottom.current = true;
    load();
  }, [load]);

  // ── 반드시 답해야 할 사항 ──
  const mustItems = useMemo(() => withWaitingPrompts(must.items, promptsRef.current), [must.items, promptsKey]); // eslint-disable-line react-hooks/exhaustive-deps
  /** 본문 물음의 갈래(선택지·설문·자유 질문) — 띠와 고정 칸이 같은 이름을 쓴다 */
  const mustShapes = useMemo(() => {
    const m: Record<string, MustShape> = {};
    for (const it of mustItems) {
      if (it.kind !== "text") continue;
      const f = textFormOf(it.response, it.summary);
      m[it.key] = shapeOf(it, f.form, f.free);
    }
    return m;
  }, [mustItems]);
  /** 요청별 '!' — 열린 항목 · 닫힌 까닭(같은 값이면 같은 객체 — 말풍선이 다시 그려지지 않게) */
  const mustFlags = useMemo(() => {
    const m = new Map<number, { open: MustItem | null; closed: MustClosed | null }>();
    const ids = new Set<number>([...mustItems.map((i) => i.turn_id), ...must.closed.map((c) => c.turn_id)].filter((x): x is number => x != null));
    for (const id of ids) {
      const f = turnFlag(id, mustItems, must.closed);
      if (f.open || f.closed) m.set(id, f);
    }
    return m;
  }, [mustItems, must.closed]);
  const mustChanged = useCallback(() => {
    onPromptsChanged();
    loadMust();
    onMustChanged?.();
    nearBottom.current = true;
    load();
  }, [onPromptsChanged, loadMust, onMustChanged, load]);
  /** 띠·카드의 [답하기] — 입력창 위 칸의 그 카드를 펼치고 카드 칸으로 초점(단추·입력칸이 아니라) */
  /** 고를 때마다 하나씩 — 같은 항목을 다시 골라도(목록 요약 → 띠) 다시 카드로 옮긴다 */
  const [focusTick, setFocusTick] = useState(0);
  /** 이미 초점을 옮긴 요청 — 그 뒤 항목 수가 바뀌어도 쓰던 입력칸에서 초점을 빼앗지 않는다 */
  const focusedTick = useRef(-1);
  const answerMust = useCallback((key: string) => {
    setMustFocusKey(key);
    setFocusTick((n) => n + 1);
  }, []);
  useEffect(() => {
    if (!mustFocus) return;
    setMustFocusKey(mustFocus.key);
    setFocusTick((n) => n + 1);
  }, [mustFocus?.key, mustFocus?.n]); // eslint-disable-line react-hooks/exhaustive-deps
  useEffect(() => {
    if (!mustFocusKey) return;
    const raf = requestAnimationFrame(() => {
      if (focusedTick.current === focusTick) return;
      const card = document.querySelector<HTMLElement>(`.must-dock [data-must-key="${CSS.escape(mustFocusKey)}"]`);
      if (!card) return; // 카드가 아직 없다(세션을 막 바꿈) — 항목이 오면 다시
      focusedTick.current = focusTick;
      card.scrollIntoView({ block: "nearest" });
      // 초점은 카드 칸(tabindex=-1)으로만 — 첫 단추가 [허용]·[보내기]인 카드에서 띠의 [답하기]·목록 요약·트레이 "첫 항목 열기" 직후
      // Enter/Space 한 번에 도구가 허용되던 것을 막는다. 열고 0.8초 동안은 주 단추의 키보드 누름도 무시한다
      armActivationGuard(Date.now());
      mustFocusTarget(card)?.focus({ preventScroll: true });
    });
    const t = window.setTimeout(() => setMustFocusKey((k) => (k === mustFocusKey ? null : k)), 2600);
    return () => {
      cancelAnimationFrame(raf);
      window.clearTimeout(t);
    };
  }, [mustFocusKey, focusTick, mustItems.length]);

  // 처음 열 때: 안 읽은 첫 결과로, 없으면 맨 아래로. 이후 갱신: 바닥 근처면 따라 내려간다.
  useLayoutEffect(() => {
    const el = scroller.current;
    if (!el || !page) return;
    if (firstLoad.current) {
      firstLoad.current = false;
      const target = firstUnread ? el.querySelector<HTMLElement>(`[data-turn="${firstUnread.id}"]`) : null;
      if (target) {
        // 결과 카드 위의 내 요청 말풍선부터 보이게(카드는 .ai-col 안에 한 겹 들어 있다)
        const user = target.closest(".pair")?.querySelector<HTMLElement>(".user-row") ?? null;
        el.scrollTop = (user ?? target).offsetTop - 64;
      } else {
        el.scrollTop = el.scrollHeight;
      }
      return;
    }
    if (nearBottom.current && !single) el.scrollTop = el.scrollHeight;
  }, [page, outbox, filtered, voice]); // eslint-disable-line react-hooks/exhaustive-deps

  // 목차에서 고른 요청으로 — 요청 말풍선이 위에 오게, 잠깐 테두리로 짚어 준다
  useLayoutEffect(() => {
    const el = scroller.current;
    const id = jumpTo.current;
    if (!el || id == null) return;
    const target = el.querySelector<HTMLElement>(`[data-pair="${id}"]`);
    if (!target) return;
    jumpTo.current = null;
    el.scrollTop = Math.max(0, target.offsetTop - 16);
    nearBottom.current = false;
    setFlashId(id);
  }, [jumpTick, turns, single]);
  useEffect(() => {
    if (flashId == null) return;
    const t = window.setTimeout(() => setFlashId(null), 1600);
    return () => window.clearTimeout(t);
  }, [flashId]);

  // 하나씩 보기에서 요청을 바꾸면 맨 위부터
  useLayoutEffect(() => {
    if (single && scroller.current) scroller.current.scrollTop = 0;
  }, [single, focusId]);

  // ⌘⇧O 요청 목록 열고 닫기 · 하나씩 보기에서 Alt+←/→ 앞뒤 요청
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && e.shiftKey && e.key.toLowerCase() === "o") {
        e.preventDefault();
        if (tocOpen) closeToc();
        else setTocOpen(true);
      } else if (single && e.altKey && (e.key === "ArrowLeft" || e.key === "ArrowRight")) {
        e.preventDefault();
        step(e.key === "ArrowLeft" ? -1 : 1);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  });

  // 보이는 결과를 읽음 처리 — 창이 앞에 있고 말풍선이 60% 이상 1초 가까이 보였을 때
  useEffect(() => {
    const el = scroller.current;
    if (!el) return;
    const timers = new Map<Element, number>();
    const flush = () => {
      const ids = [...readQueue.current];
      if (!ids.length) return;
      readQueue.current.clear();
      api.markRead(ids).then(() => {
        applyRead(ids, new Date().toISOString());
        onRead();
      });
    };
    const io = new IntersectionObserver(
      (entries) => {
        for (const en of entries) {
          const id = Number((en.target as HTMLElement).dataset.turn);
          if (en.isIntersecting && en.intersectionRatio >= 0.6) {
            if (!timers.has(en.target)) {
              timers.set(
                en.target,
                window.setTimeout(() => {
                  timers.delete(en.target);
                  if (document.hasFocus()) {
                    readQueue.current.add(id);
                    flush();
                  }
                }, 900),
              );
            }
          } else if (timers.has(en.target)) {
            clearTimeout(timers.get(en.target));
            timers.delete(en.target);
          }
        }
      },
      { root: el, threshold: [0, 0.6, 1] },
    );
    el.querySelectorAll<HTMLElement>(".ai[data-unread='1']").forEach((n) => io.observe(n));
    return () => {
      io.disconnect();
      timers.forEach((t) => clearTimeout(t));
    };
  }, [shownTurns, onRead, applyRead]);

  /** 화면 위쪽에 걸친 요청 — 요청 쌍은 위에서 아래로 쌓이므로 이진 탐색 */
  const findCurrent = useCallback(() => {
    const el = scroller.current;
    if (!el) return;
    const pairs = el.querySelectorAll<HTMLElement>(".pair[data-pair]");
    const y = el.scrollTop + 24;
    let lo = 0;
    let hi = pairs.length - 1;
    let hit = -1;
    while (lo <= hi) {
      const mid = (lo + hi) >> 1;
      const p = pairs[mid];
      if (p.offsetTop + p.offsetHeight <= y) lo = mid + 1;
      else {
        hit = mid;
        hi = mid - 1;
      }
    }
    const id = hit >= 0 ? Number(pairs[hit].dataset.pair) : null;
    setCurrentId((cur) => (cur === id ? cur : id));
  }, []);
  const curFrame = useRef(0);
  const onScroll = () => {
    const el = scroller.current;
    if (!el) return;
    nearBottom.current = el.scrollHeight - el.scrollTop - el.clientHeight < 80;
    // 목록을 열어 둔 때만, 한 프레임에 한 번
    if (!tocOpen || single || curFrame.current) return;
    curFrame.current = requestAnimationFrame(() => {
      curFrame.current = 0;
      findCurrent();
    });
  };
  useEffect(() => () => cancelAnimationFrame(curFrame.current), []);
  // 목록을 열 때 지금 보고 있는 요청을 짚는다(스크롤 전에도)
  useEffect(() => {
    if (tocOpen && !single && page) findCurrent();
  }, [tocOpen, single, page != null, findCurrent]); // eslint-disable-line react-hooks/exhaustive-deps

  const loadOlder = async () => {
    const first = turns[0];
    if (!first) return;
    const el = scroller.current;
    const before = el ? el.scrollHeight - el.scrollTop : 0;
    const p = await api.getChat(sessionId, first.seq, 60);
    setOlder((o) => [...p.turns, ...o]);
    setHasMoreOlder(p.has_more);
    requestAnimationFrame(() => {
      if (el) el.scrollTop = el.scrollHeight - before;
    });
  };

  const jumpUnread = () => {
    const el = scroller.current;
    const next = visible.find(isUnread);
    if (!el || !next) return;
    if (single) {
      setFocusId(next.id);
      setCurrentId(next.id);
      return;
    }
    const target = el.querySelector<HTMLElement>(`[data-turn="${next.id}"]`);
    target?.scrollIntoView({ behavior: "smooth", block: "center" });
  };

  // 더보기 › 터미널에서 작업 폴더 열기 + 실패 안내 띠(TerminalOpen.tsx) — 훅이라 아래 분기 앞
  const term = useTerminalOpen(sessionId);

  if (!page || page.session.id !== sessionId)
    return (
      <section className="chat loading">
        <header className="chat-head drag-bar" data-tauri-drag-region="deep" title={DRAG_HINT} />
      </section>
    );
  const s = page.session;
  const live = s.live_status ? LIVE_LABEL[s.live_status] ?? s.live_status : "세션 종료";
  const branch = s.git_branch && s.git_branch !== "HEAD" ? s.git_branch : null;
  const folder = s.project_name || s.project_dir;

  // 머리줄에 늘 둘 필요가 없는 것 — 세션 정보 · 태그 · 읽음 · 고정 · 보관 · 폰 답
  const moreItems: MenuEntry[] = [
    {
      info: (
        <>
          {s.project_dir && <span className="mi-line mono" title={s.project_dir}>{s.project_dir}</span>}
          <span className="mi-line">
            {[branch, s.agent === "codex" ? `Codex${s.cc_version ? ` ${s.cc_version}` : ""}` : null, s.model ? modelName(s.model) : null, s.cost_usd != null ? `누적 ${usd(s.cost_usd)}` : null]
              .filter(Boolean)
              .join(" · ") || "—"}
          </span>
        </>
      ),
    },
    "sep",
    term.item,
    {
      label: "태그로 거르기",
      icon: <TagIcon size={14} />,
      checked: tagBarOn,
      title: "대화 위에 이 세션의 태그 칩 줄을 보이고 고른 태그의 요청만 봅니다",
      onClick: () => {
        // 끄면 거르기도 푼다(걸러진 채 칩 줄만 숨으면 왜 요청이 빠졌는지 알 수 없다)
        if (tagBarOn) {
          setTagBarOpen(false);
          setFilter(NO_FILTER);
        } else setTagBarOpen(true);
      },
    },
    { label: "태그 관리…", icon: <Settings2 size={14} />, title: "태그 관리 — 태그·자동 규칙", onClick: onManageTags },
    "sep",
    { label: "이 세션 모두 읽음", icon: <CheckCheck size={14} />, disabled: !sessionUnread, onClick: readAllHere },
    {
      label: s.pinned ? "고정 해제" : "목록 위에 고정",
      icon: s.pinned ? <PinOff size={14} /> : <Pin size={14} />,
      onClick: async () => {
        await api.setPinned(sessionId, !s.pinned);
        await load();
        onRead();
      },
    },
    {
      label: s.archived ? "목록으로 되돌리기" : "보관",
      icon: s.archived ? <ArchiveRestore size={14} /> : <Archive size={14} />,
      title: s.archived ? "목록으로 되돌리기" : "보관 — 목록과 폰에서 빼고 기록 검색에는 남깁니다",
      onClick: async () => {
        await api.setHidden(sessionId, !s.archived);
        await load();
        onRead();
        toast(s.archived ? "목록으로 되돌렸습니다" : `보관했습니다 — 기록(${kbd("⌘⇧F")}) › 세션 › 보관함에서 되돌릴 수 있습니다`);
      },
    },
    "sep",
    {
      label: "세션 설정 — 모드·모델·effort…",
      icon: <SlidersHorizontal size={14} />,
      title: "이 세션의 권한 모드·모델·effort 를 보고 바꿉니다 — 이 앱이 다음에 이어 실행할 때부터(허용 확인 카드에서는 모드를 바로)",
      onClick: () => setCtlOpen(true),
    },
    {
      label: "대화 압축",
      hint: "/compact",
      icon: <Minimize2 size={14} />,
      title: cmdTitle(slash.view, "compact"),
      onClick: () => slash.run("compact"),
    },
    {
      label: "대화 비우기…",
      hint: "/clear",
      icon: <Eraser size={14} />,
      danger: true,
      title: cmdTitle(slash.view, "clear"),
      onClick: () => slash.run("clear"),
    },
    "sep",
    {
      label: "폰에서 답 받기",
      icon: <Smartphone size={14} />,
      checked: s.conoti_mode === 0,
      title: "연결된 폰(코노티 앱)에서 이 세션에 답을 보내 작업을 이어갈 수 있게 할지 — 폰 연결은 설정에서",
      onClick: async () => {
        const next = s.conoti_mode === 0 ? 1 : 0;
        await api.conotiSetSessionMode(sessionId, next);
        await load();
        toast(next === 0 ? "이 세션은 폰 답을 받습니다" : "이 세션은 폰 답을 받지 않습니다");
      },
    },
  ];

  let lastDay = "";
  return (
    <section className={`chat ${s.ended ? `ended st-${s.ended.state}` : ""}${holding ? " holding" : ""}`} inert={holding || undefined} aria-busy={holding || undefined}>
      <header className="chat-head drag-bar" data-tauri-drag-region="deep" title={DRAG_HINT}>
        <div className="chat-title">
          <h1 className={s.named ? "" : "unnamed"} title={s.name}>
            {s.name}
          </h1>
          <div className="chat-sub">
            <span className={`live ${s.live_status ?? "off"}`}>{live}</span>
            {folder && <span title={[s.project_dir, branch].filter(Boolean).join(" · ")}>{folder}</span>}
            {s.agent === "codex" && (
              <span className="agent-tag" title="OpenAI Codex 세션 — 기록은 ~/.codex/sessions">
                Codex
              </span>
            )}
          </div>
        </div>
        <div className="chat-actions">
          {s.send_mode === "terminal" && (
            <span className="chan-warn" title="실행 중인 세션에 앱·폰에서 말을 넣으려면 설정에서 훅을 다시 설치하세요">
              훅 업데이트 필요
            </span>
          )}
          <button
            className="text-btn"
            aria-label={s.attach_command ? "터미널에서 열기" : "이어가기"}
            title={s.attach_command ?? (s.resume_shells?.length ? "쓰는 셸을 골라 이어가기 명령을 복사" : s.resume_command)}
            onClick={async (e) => {
              // Windows: 셸마다 문법이 달라 고르게 한다(백그라운드 세션을 여는 명령은 어느 셸에서나 같다)
              if (!s.attach_command && s.resume_shells?.length) {
                const r = e.currentTarget.getBoundingClientRect();
                setShellMenu({ x: r.left, y: r.bottom + 4 });
                return;
              }
              await copyCommand(s.attach_command ?? s.resume_command, s.attach_command ? "백그라운드 세션을 여는 명령을 복사했습니다" : "이어가기 명령을 복사했습니다");
            }}
          >
            <SquareTerminal size={16} /> <span className="btn-label">{s.attach_command ? "터미널에서 열기" : "이어가기"}</span>
          </button>
          {shellMenu && s.resume_shells && (
            <ShellMenu
              x={shellMenu.x}
              y={shellMenu.y}
              items={s.resume_shells}
              onClose={closeShellMenu}
              onPick={(command) => copyCommand(command, "이어가기 명령을 복사했습니다")}
            />
          )}
          {copyFail !== null && <CopyFallback text={copyFail} onClose={closeCopyFail} />}
          <button
            className={`icon-btn ${tocOpen ? "on" : ""}`}
            title={`요청 목록 ${s.turns}개 — 골라서 그 자리로 가거나 하나만 보기 (${kbd("⌘⇧O")})`}
            aria-pressed={tocOpen}
            onClick={() => (tocOpen ? closeToc() : setTocOpen(true))}
          >
            <ListOrdered size={17} />
          </button>
          <GitButton sessionId={sessionId} />
          <MoreMenu items={moreItems} title="더보기 — 세션 정보 · 태그 · 읽음 · 고정 · 보관 · 폰 답" />
        </div>
      </header>

      {/* 반드시 답해야 할 사항 — 머리 바로 아래 · 스크롤 칸 밖이라 새 요청·긴 대화와 상관없이 늘 보인다 */}
      {term.notice}
      <MustBand items={mustItems} shapes={mustShapes} onAnswer={answerMust} />
      <SlashBar s={slash} onOpenSession={(sid) => onOpenSession?.(sid)} />
      {slash.confirm && <ClearConfirm s={slash} name={s.name} />}
      {ctlOpen && <SessionCtlDialog sessionId={sessionId} onClose={() => setCtlOpen(false)} toast={toast} />}

      {s.archived && (
        <div className="archived-bar" title="목록과 폰에는 보이지 않고, 새 요청이나 결과가 오면(여기서 보내도) 저절로 목록으로 돌아옵니다">
          <Archive size={14} />
          <span>보관한 세션 — 새 요청이 오면 목록으로 돌아옵니다</span>
          <button
            className="more"
            onClick={async () => {
              await api.setHidden(sessionId, false);
              await load();
              onRead();
            }}
          >
            목록으로 되돌리기
          </button>
        </div>
      )}

      {s.ended && (
        <div
          className={`ended-bar st-${s.ended.state}`}
          title={
            s.ended.state === "purge"
              ? `${fullTime(s.ended.purge_at).slice(0, 10)}에 이 앱의 사본이 삭제됩니다 — Claude Code 에서 /resume·/rewind 로 되돌릴 수 있는 기간이 끝난 뒤입니다. 이어서 쓰면 취소됩니다.`
              : s.ended.state === "keep"
                ? "자동으로 지워지지 않고 이력 탭·이력 찾기에서 볼 수 있습니다"
                : "처리를 정할 때까지 자동으로 지워지지 않습니다"
          }
        >
          <Clock size={14} />
          <span>
            {s.ended.state === "keep" ? (
              <>/clear 로 끝난 대화 · <strong>이력으로 보관 중</strong></>
            ) : s.ended.state === "ask" ? (
              <>/clear 로 끝난 대화 · 처리 미정(자동으로 지우지 않음)</>
            ) : (
              <>
                /clear 로 끝난 대화 · <strong>{daysLeft(s.ended.purge_at) ?? "?"}일 뒤 삭제</strong>
              </>
            )}
          </span>
          {s.ended.state !== "keep" && (
            <button
              className="more"
              onClick={async () => {
                await api.clearDecide([sessionId], "keep");
                await load();
                onRead();
                toast("이력으로 보관합니다 — 이력 탭에서 볼 수 있습니다");
              }}
            >
              이력으로 보관
            </button>
          )}
          {s.ended.state !== "purge" && (
            <button
              className="more"
              onClick={async () => {
                await api.clearDecide([sessionId], "purge");
                await load();
                onRead();
                toast("삭제 예약했습니다");
              }}
            >
              삭제 예약
            </button>
          )}
          {s.ended.state === "purge" && !s.ended.asked && (
            <button
              className="more"
              onClick={async () => {
                await api.clearAck([sessionId]);
                await load();
                onRead();
              }}
            >
              그대로 두기
            </button>
          )}
        </div>
      )}

      {pending.length > 0 && (
        <div className="confirm-bar">
          {pending.map((r) => (
            <div key={r.reply_id} className="confirm-item">
              <strong>폰 답</strong>
              <span className="c-text">{r.text || (r.atts?.length ? "(이미지만 보냄)" : "")}</span>
              {r.atts?.length > 0 && <AttStrip ids={r.atts} px={36} onOpen={openImages} />}
              <button
                className="btn primary"
                onClick={async () => {
                  await api.conotiDecide(r.reply_id, true);
                  toast("세션에 전달합니다");
                  load();
                }}
              >
                전달
              </button>
              <button
                className="btn"
                onClick={async () => {
                  await api.conotiDecide(r.reply_id, false);
                  toast("거절했습니다");
                  load();
                }}
              >
                거절
              </button>
            </div>
          ))}
        </div>
      )}

      {tagBarOn && (
        <TagBar
          sessionId={sessionId}
          refreshKey={refreshKey + tagTick}
          filter={filter}
          onFilter={setFilter}
          onManage={onManageTags}
          onContext={(text) => setSeed({ text, atts: [], n: Date.now(), prepend: true })}
          onClose={() => {
            setTagBarOpen(false);
            setFilter(NO_FILTER);
          }}
          toast={toast}
        />
      )}

      <div className={`chat-body ${tocOpen ? "with-toc" : ""} ${sessionUnread > 0 ? "has-jump" : ""}`}>
        <div className="chat-scroll" ref={scroller} onScroll={onScroll}>
          {single && (
            <div className="focus-bar">
              <button className="icon-btn" title="앞 요청 (Alt+←)" disabled={focusIndex <= 0} onClick={() => step(-1)}>
                <ChevronLeft size={16} />
              </button>
              <span className="focus-pos">
                요청 <strong>{focusIndex + 1}</strong> / {order.length}
              </span>
              <button
                className="icon-btn"
                title="다음 요청 (Alt+→)"
                disabled={focusIndex < 0 || focusIndex >= order.length - 1}
                onClick={() => step(1)}
              >
                <ChevronRight size={16} />
              </button>
              <span className="focus-title">{focusIndex >= 0 && outline ? outlineTitle(outline[focusIndex]) : ""}</span>
              <button className="more" onClick={() => setMode(false)}>
                대화 이어 보기
              </button>
            </div>
          )}
          <div className="chat-inner">
            {hasMoreOlder && !single && !filterOn && (
              <button className="load-older" onClick={loadOlder}>
                이전 요청 더 보기
              </button>
            )}
            {shownTurns.map((t) => {
              const key = dayKey(t.prompt_at);
              const showDay = key !== lastDay;
              lastDay = key;
              const dp = dayParts(t.prompt_at);
              const notes = voicePlace.before.get(t.id);
              return (
                <Fragment key={t.id}>
                {notes?.map((n) => <VoiceCard key={`v${n.id}`} note={n} toast={toast} onChanged={load} />)}
                <div className={`pair ${flashId === t.id ? "flash" : ""}`} data-pair={t.id}>
                  {showDay && (
                    <div className="day">
                      <span className="day-label">
                        {dp.rest === "오늘" ? "오늘" : `${dp.rest.replace(/ .*/, "")} ${dp.day}일 ${dp.rest.replace(/^\S+ /, "")}`}
                      </span>
                    </div>
                  )}
                  {firstUnread?.id === t.id && !single && (
                    <div className="unread-rule">
                      <span>안 읽은 결과 {unreadCount}</span>
                    </div>
                  )}
                  {/* 요청 카드 하나가 렌더 오류를 내도 대화 전체는 그대로 — 그 요청 내용이 바뀌면(t 가 새 객체) 다시 그려 본다 */}
                  <ErrorBoundary where="turn" kind="card" resetKey={t}>
                  <UserBubble t={t} onOpenImages={openImages} onReply={reply} onJump={jumpToSeq} onTags={(anchor) => setPicker({ id: t.id, anchor })} onTagsChanged={refreshTags} />
                  <AiBubble
                    t={t}
                    open={openTurnId === t.id}
                    onOpenTurn={onOpenTurn}
                    onReply={reply}
                    sessionId={sessionId}
                    isLast={t.id === lastId}
                    sent={sentByTurn.get(t.id) ?? null}
                    onAnswered={onAnswered}
                    must={mustFlags.get(t.id) ?? null}
                    onMustJump={answerMust}
                  />
                  </ErrorBoundary>
                </div>
                </Fragment>
              );
            })}
            {filterOn && filtered && filtered.length === 0 && <p className="tag-empty">고른 태그가 붙은 요청이 없습니다.</p>}
            {voicePlace.tail.map((n) => (
              <VoiceCard key={`v${n.id}`} note={n} toast={toast} onChanged={load} />
            ))}
            {!single &&
              !filterOn &&
              outbox.map((o) => (
              <OutboxBubble
                key={o.rid}
                o={o}
                onOpenImages={openImages}
                onCancel={async () => {
                  await api.cancelMessage(o.rid);
                  load();
                }}
                onRewrite={async () => {
                  setSeed({ text: o.text ?? "", atts: o.atts ?? [], n: Date.now() });
                  await api.cancelMessage(o.rid);
                  load();
                }}
              />
            ))}
          </div>
        </div>

        {sessionUnread > 0 && (
          <div className="jump-group">
            <button className="jump-read" onClick={readAllHere} title="이 세션의 안 읽은 결과를 한 번에 읽음으로 — 되돌릴 수 있습니다" aria-label="이 세션 모두 읽음">
              <CheckCheck size={15} />
            </button>
            {unreadCount > 0 && (
              <button className="jump" onClick={jumpUnread} title="다음 안 읽은 결과로">
                <ArrowDown size={16} />
                <span>{unreadCount}</span>
              </button>
            )}
          </div>
        )}
        {tocOpen && (
          <Outline
            rows={outline}
            currentId={single ? focusId : currentId}
            unreadOf={unreadOf}
            tagFilter={filterOn ? filter : null}
            single={single}
            onSingle={setMode}
            onPick={pick}
            onClose={closeToc}
          />
        )}
      </div>

      {/* 입력창 바로 위 고정 칸 — 열린 항목마다 별도 카드(오래된 것 먼저 · 순번 · 대기 시간), 뒤에 쌓이는 새 요청에 가려지지 않는다 */}
      <MustDock
        sessionId={sessionId}
        items={mustItems}
        closed={must.closed}
        prompts={prompts}
        sentByTurn={sentByTurn}
        focus={mustFocusKey}
        onChanged={mustChanged}
        onShowTurn={showTurn}
      />
      <SubagentPill turns={turns} prompts={prompts} />
      <Composer
        session={s}
        slash={slash}
        seed={seed}
        toast={toast}
        quote={quote}
        onClearQuote={() => setQuote(null)}
        onJump={jumpToSeq}
        voiceRefs={voiceRefCount(voice)}
        onSkipVoice={() => {
          api
            .voiceSkipSession(sessionId)
            .then(() => toast("음성 대화를 이번 요청에 붙이지 않습니다"))
            .catch(() => toast("바꾸지 못했습니다"))
            .finally(load);
        }}
        onSent={() => {
          nearBottom.current = true;
          load();
        }}
        extra={
          <>
            <CtlChips view={ctlView} onOpen={() => setCtlOpen(true)} />
            <ContextMeter turns={turns} agent={s.agent} />
            <StopButton sessionId={sessionId} turnId={stopTarget(turns)} onStopped={load} toast={toast} />
          </>
        }
      />
      {picker && (
        <TagPicker
          turnId={picker.id}
          sessionId={sessionId}
          current={(visible.find((t) => t.id === picker.id) ?? turnById.get(picker.id))?.tags ?? []}
          anchor={picker.anchor}
          onClose={() => setPicker(null)}
          onChanged={refreshTags}
          toast={toast}
        />
      )}
      {viewer && <Lightbox ids={viewer.ids} index={viewer.index} onClose={() => setViewer(null)} toast={toast} />}
    </section>
  );
}

/** 보냈지만 아직 대화에 요청으로 잡히지 않은 말 */
function OutboxBubble({
  o,
  onCancel,
  onRewrite,
  onOpenImages,
}: {
  o: OutboxItem;
  onCancel: () => void;
  onRewrite: () => void;
  onOpenImages: (ids: string[], index: number) => void;
}) {
  const state =
    o.state === "confirm"
      ? "PC 확인 대기 — 위에서 전달하거나 거절하세요"
      : o.state === "delivering"
        ? (o.note ?? "보내는 중…")
        : o.state === "delivered"
          ? `전달됨${o.note ? ` · ${o.note}` : ""}`
          : `보내지 못함${o.note ? ` — ${o.note}` : ""}`;
  return (
    <div className="user-row">
      <div className={`user pending s-${o.state}`}>
        <div className="who">
          {o.from_phone ? (
            <span className="via-phone">{o.sched ? "나 · 폰에서 예약" : "나 · 폰에서"}</span>
          ) : o.sched ? (
            "나 · Conoti AI 예약"
          ) : (
            "나 · Conoti AI"
          )}
          <time>{clock(o.at)}</time>
        </div>
        {o.quote && (
          <div className="quote-block">
            <span className="q-label">{quoteLabel(o.quote)}에 답장</span>
          </div>
        )}
        {o.text && <div className="user-text">{o.text}</div>}
        <AttStrip ids={(o.atts ?? []).map((a) => a.id)} onOpen={onOpenImages} />
        <div className="send-state">
          {(o.state === "delivering" || o.state === "delivered") && <Loader2 size={12} className="spin" />}
          <span>{state}</span>
          {/* 예약이 넣은 줄은 폰이 건 것이어도 PC 에서 거둘 수 있다(conoti::cancel_desktop) */}
          {(!o.from_phone || o.sched) && o.state === "delivering" && (
            <button className="more" onClick={onCancel}>
              취소
            </button>
          )}
          {(!o.from_phone || o.sched) && o.state === "rejected" && !o.answer && (
            <>
              <button className="more" onClick={onRewrite}>
                다시 쓰기
              </button>
              <button className="more" onClick={onCancel}>
                지우기
              </button>
            </>
          )}
          {/* 답 카드에서 보낸 답 — 고쳐 다시 보내기는 답 카드에서만(입력창으로 옮기면 민감 표시·가림 없이 나간다) */}
          {!o.from_phone && o.state === "rejected" && o.answer && (
            <>
              <span>위 답 카드에서 고쳐 다시 보낼 수 있습니다</span>
              <button className="more" onClick={onCancel}>
                지우기
              </button>
            </>
          )}
        </div>
      </div>
    </div>
  );
}

const UserBubble = memo(function UserBubble({
  t,
  onOpenImages,
  onReply,
  onJump,
  onTags,
  onTagsChanged,
}: {
  t: Turn;
  onOpenImages: (ids: string[], index: number) => void;
  onReply: (t: Turn, part: QuotePart) => void;
  onJump: (seq: number) => void;
  onTags: (anchor: DOMRect) => void;
  onTagsChanged: () => void;
}) {
  const [more, setMore] = useState(false);
  const { byId } = useTags();
  const phone = phoneReply(t.prompt_text);
  const { quote, rest } = splitQuote((phone ? phone.body : t.prompt_text) ?? "");
  const text = rest.trim();
  const long = text.length > 600 || text.split("\n").length > 12;
  // 보낸 곳 — 터미널에서 직접 친 말("나")이 아닐 때만 말풍선 위에 한 줄(정보가 있을 때만 보인다)
  const via = phone
    ? `폰에서${phone.title ? ` — ${phone.title}` : ""}`
    : t.origin === "peer"
      ? `${t.peer_name ?? "다른 세션"} 이 보냄`
      : t.origin === "inbox"
        ? "Conoti AI 에서"
        : t.origin === "sched"
          ? "Conoti AI 예약"
          : t.origin === "image"
            ? "Conoti AI 이미지 위임 결과"
          : t.origin === "task"
            ? "Conoti AI 작업 위임 결과"
          : t.origin === "channel"
            ? "채널에서 옴"
            : null;
  const src = t.prompt_source === "queued" ? "대기열" : t.prompt_source === "mid-turn" ? "작업 중에 보냄" : null;
  // 모델이 제안한 태그는 받아들일지 정해야 하니 늘 보이고, 나머지 태그는 마우스를 올렸을 때 아래 줄에 글자로만
  const pending = (t.tags ?? []).filter((x) => x.state === "ai");
  const settled = (t.tags ?? []).filter((x) => x.state !== "ai" && byId.has(x.id));
  return (
    <div className="user-row">
      <div className="user-col">
        <div className="user">
          {(via || src) && <div className="who">{[via, src].filter(Boolean).join(" · ")}</div>}
          {quote && <QuoteBlock q={quote} onJump={onJump} />}
          {t.slash_command && <code className="slash">{t.slash_command}</code>}
          {text && <div className={`user-text ${long && !more ? "clamp" : ""}`}>{text}</div>}
          {long && (
            <button className="more" onClick={() => setMore(!more)}>
              {more ? "접기" : "더 보기"}
            </button>
          )}
          <AttStrip ids={t.atts ?? []} onOpen={onOpenImages} />
          {(t.voice?.length ?? 0) > 0 && (
            <div className="voice-ref-note" title="이 요청에 음성 대화 받아쓰기를 참고로 함께 보냈습니다(예약 전송 제외)">
              <Mic size={12} aria-hidden /> 음성 대화 {t.voice!.length}건 참고로 함께 보냄
            </div>
          )}
        </div>
        {pending.length > 0 && <TagBadges tags={pending} turnId={t.id} onChanged={onTagsChanged} />}
        <div className="msg-actions">
          {settled.length > 0 && <span className="msg-tags">{settled.map((x) => `#${byId.get(x.id)!.name}`).join(" ")}</span>}
          <time title={fullTime(t.prompt_at)}>{clock(t.prompt_at)}</time>
          <button className="act-btn" title="이 요청에 답장" aria-label="이 요청에 답장" onClick={() => onReply(t, "prompt")}>
            <Reply size={14} />
          </button>
          <button className="act-btn" title="이 요청의 태그 고치기" aria-label="이 요청의 태그 고치기" onClick={(e) => onTags(e.currentTarget.getBoundingClientRect())}>
            <TagIcon size={14} />
          </button>
        </div>
      </div>
    </div>
  );
});

function StatusIcon({ t }: { t: Turn }) {
  if (t.status === "running" || t.status === "background") return <Loader2 size={15} className="spin" />;
  if (t.status === "waiting") return <PauseCircle size={15} />;
  if (t.status === "interrupted" || t.status === "stopped") return <CircleSlash size={15} />;
  if (t.needs_input) return <CircleHelp size={15} />;
  return <Check size={15} />;
}

/** 요청 뒤 지난 시간 — 이 숫자만 1초마다 다시 그린다(예전엔 대화 전체가 1초마다 다시 그려졌다) */
function Elapsed({ since }: { since: string }) {
  const [now, setNow] = useState(Date.now());
  useEffect(() => {
    const id = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(id);
  }, []);
  return <>{numeral(now - new Date(since).getTime())}</>;
}

/** 보낸 말 위의 인용 — 누르면 그 요청으로 */
function QuoteBlock({ q, onJump }: { q: Quote; onJump: (seq: number) => void }) {
  return (
    <button className="quote-block" title="답장한 요청으로 가기" onClick={() => onJump(q.seq)}>
      <span className="q-label">{quoteLabel(q)}</span>
      <span className="q-text">{q.text}</span>
    </button>
  );
}

const AiBubble = memo(function AiBubble({
  t,
  open,
  onOpenTurn,
  onReply,
  sessionId,
  isLast,
  sent,
  onAnswered,
  must,
  onMustJump,
}: {
  t: Turn;
  open: boolean;
  onOpenTurn: (id: number) => void;
  onReply: (t: Turn, part: QuotePart) => void;
  sessionId: string;
  /** 세션의 마지막 요청 — 끝난 응답의 선택지·설문에 답 카드를 붙인다 */
  isLast: boolean;
  /** 이 결과에 보낸 설문·선택 답(실패하면 같은 답 카드에서 수정·재시도) */
  sent: SentPrompt | null;
  onAnswered: () => void;
  /** 반드시 답해야 할 물음 — 열려 있으면 '!' 와 "반드시 답해야 합니다"(답 칸은 입력창 위 고정 칸에 — 두 곳에 두지 않는다), 닫혔으면 그 까닭 */
  must: { open: MustItem | null; closed: MustClosed | null } | null;
  onMustJump: (key: string) => void;
}) {
  const st = statusView(t.status, t.needs_input, t.pending_bg);
  const live = t.status === "running" || t.status === "background" || t.status === "waiting";
  const unread = isUnread(t);
  const onOpen = () => onOpenTurn(t.id);
  const attention = attentionOf(t);
  // 응답 끝의 결정 영역(물음 + 선택지) — 결과 요약 바로 아래에 접지 않고 붙는다. 글이 같으면 다시 재지 않는다
  const decision = useMemo(() => decisionFor(t), [t.status, t.response_text]);
  // 결과 · 원인 · 과정 나누기와 요약(src/digest.ts) — 작업 중인 요청은 글이 아직 바뀌어 지금처럼 결과 칸 하나로
  const structured = t.status !== "running";
  const view = useMemo(() => responseView(t), [t.response_text, t.summary, t.digest]);
  // 추정 배지(응답 끝 물음)는 결정 영역이 같은 물음을 선택지와 함께 보여 주니 뺀다 — 확정(질문 도구·승인 대기)은 그대로
  const badge = attention && (attention.sure || !decision) ? attention : null;
  // 기본 표시 — 결과 요약 · 결정 영역(겹침을 빼는 규칙은 `frontOf`)
  const front = frontOf(view, decision, attention);
  const shownDecision = front.decision;
  // 끝난 결정 영역의 폼은 같은 자리에 둔다. 마지막 요청 여부와 조회 결과가 엇갈려도 전송한 draft를 잃지 않는다.
  // 답하지 않은 지난 폼은 AnswerForm의 active로 숨긴다.
  const form = useMemo(() => (t.status === "done" && shownDecision ? promptOf(shownDecision) : null), [t.status, shownDecision]);
  // [답하지 않겠습니다]로 닫은 물음엔 답 칸을 다시 내지 않는다(까닭 줄만)
  const declined = must?.closed?.how === "decline" || must?.closed?.how === "quiet";
  const step = t.last_step;
  const stepLine =
    live && step
      ? step[0] === "tool"
        ? `${toolName(step[1])} — ${step[2] ?? ""}`
        : step[0] === "task"
          ? `백그라운드 알림 — ${step[2] ?? ""}`
          : (step[2] ?? "").split("\n")[0]
      : null;

  // 평소엔 결과 본문(+ 응답 필요)만. 상태 줄은 "완료"가 아닐 때 · 안 읽음 · 별표일 때만 보인다
  const quietDone = st.tone === "done" && !unread && !t.starred;
  const hasDetails =
    !!understandingOf(t.understanding, t.response_text) ||
    isFinished(t.status) ||
    t.tool_calls > 0 ||
    (structured && (!!view.cause || !!view.process || (!view.whole && !!view.summary)));

  return (
    <div className="ai-col">
      <div
        className={`ai tone-${st.tone} ${unread ? "unread" : ""} ${open ? "open" : ""}`}
        data-turn={t.id}
        data-unread={unread ? "1" : "0"}
        onClick={(e) => {
          const tag = (e.target as HTMLElement).closest("a,button,.tc-details,.pf");
          if (!tag) onOpen();
        }}
      >
        {!quietDone && (
          <div className="ai-head">
            <span className="ai-status">
              {st.tone !== "done" && <StatusIcon t={t} />}
              {st.tone !== "done" && st.label}
              {live && (
                <span className="ai-elapsed" title="요청 후 지난 시간">
                  <Elapsed since={t.prompt_at} />
                </span>
              )}
              {unread && <span className="new">새 결과</span>}
              {t.starred && <Star size={13} className="star" aria-label="별표" />}
            </span>
          </div>
        )}

        {/* 반드시 답해야 할 물음 — 카드 맨 위에 '!' 와 문구(읽음·별표와 상관없이 답하거나 [답하지 않겠습니다]까지) */}
        {must?.open && <MustFlag open={must.open} closed={null} onJump={onMustJump} />}
        {/* 카드 순서: (질문은 위 말풍선) 확정 응답 필요 · 결과 요약 · 응답 필요(물음 + 선택지 전부) — 결과 상세 · 원인 · 과정 · 이해 · 비용은 "상세 보기"에 */}
        {badge && <AttentionBadge a={badge} ask={t.digest?.ask?.trim() || null} askModel={t.digest?.model} />}
        {/* 응답 필요 상자가 이미 질문을 옮겨 적었으면 "지금:" 줄은 되풀이라 뺀다(승인 대기처럼 항목이 없을 때만 무엇을 기다리는지 보인다) */}
        {stepLine && !attention?.items.length && <div className="ai-step">지금: {stepLine}</div>}
        {structured ? (
          <>
            {/* 결정 영역이 응답 전부면(물음·선택지만 있는 응답) 결과 칸에 같은 글을 되풀이하지 않는다 — 모델 요약은 따로 보인다 */}
            {front.summary && <ResultSummary t={t} v={view} />}
            {shownDecision && <DecisionBlock d={shownDecision} a={attention} ask={t.digest?.ask} askModel={t.digest?.model} />}
            {/* 열린 반드시 답해야 할 물음의 답 칸은 입력창 위 고정 칸에(두 곳에 두지 않는다) · [답하지 않겠습니다]로 닫은 물음엔 답 칸을 다시 내지 않는다 */}
            {!must?.open && !declined && (form ? <AnswerForm key={t.id} t={t} sessionId={sessionId} form={form} sent={sent} active={isLast || (sent !== null && sent.state !== "gone")} onSent={onAnswered} /> : sent && <AnswerSent s={sent} />)}
            {declined && sent && <AnswerSent s={sent} />}
            {must?.closed && <MustFlag open={null} closed={must.closed} />}
          </>
        ) : (
          <ResultBlock t={t} decision={decision} attention={attention} />
        )}
        {hasDetails && <Details t={t} view={structured ? view : null} decision={shownDecision} />}
      </div>
      <div className="msg-actions ai-actions">
        <time title={t.ended_at ? `끝 ${fullTime(t.ended_at)} · 걸린 시간 ${duration(t.duration_ms)}` : fullTime(t.prompt_at)}>
          {t.ended_at ? `${clock(t.ended_at)} · ${duration(t.duration_ms)}` : clock(t.prompt_at)}
        </time>
        <button className="act-btn" title="이 결과에 답장" aria-label="이 결과에 답장" onClick={() => onReply(t, "response")}>
          <Reply size={14} />
        </button>
        <button className="act-btn open-doc" title="문서로 보기 — 결과 먼저 전부 · 복사 · 저장" aria-label="문서로 보기" onClick={onOpen}>
          <FileText size={14} />
        </button>
      </div>
    </div>
  );
});

/**
 * 상세 보기 — 결과 상세 · 원인(요약 → 상세) · 과정(요약 → 상세 · 도구 기록) · 이해 · 비용 · 응답 원문. 기본은 흐린 한 줄(도구 요약 + 오류 표식), 누르면 펼친다.
 * `view` 가 없으면(작업 중) 지금처럼 이해 · 과정 · 비용만.
 */
function Details({ t, view, decision }: { t: Turn; view: ResponseView | null; decision: Decision | null }) {
  const [open, setOpen] = useState(false);
  const sum = processSummary({ toolCalls: t.tool_calls, files: t.files_changed, subagents: t.subagent_count, errors: 0 }, toolName);
  const parts = view ? ["결과 상세", view.cause ? "원인" : null, "과정"].filter(Boolean).join(" · ") : null;
  return (
    <div className={`tc-details ${open ? "open" : ""}`}>
      <button
        className="tc-details-head"
        aria-expanded={open}
        onClick={() => setOpen(!open)}
        title={open ? "상세 접기" : view ? `${parts} · 이해 · 비용 펼치기` : "이해 · 과정 · 비용 펼치기"}
      >
        {open ? <ChevronDown size={13} /> : <ChevronRight size={13} />}
        <span className="tc-details-sum">{open ? "상세" : view ? `상세 보기 · ${sum}` : sum}</span>
        {!open && t.error_count > 0 && (
          <span className="tc-flag">
            <AlertTriangle size={11} /> 오류 {t.error_count}
          </span>
        )}
        {!open && t.status === "interrupted" && (
          <span className={`tc-flag${stoppedAt(t) ? " stopped" : ""}`} title={stoppedAt(t) ? STOP_TEXT.stoppedTitle(fullTime(stoppedAt(t))) : undefined}>
            <CircleSlash size={11} /> {STOP_TEXT.stoppedFlag}
          </span>
        )}
      </button>
      {open &&
        (view ? (
          <div className="tc-details-body">
            <DetailSections t={t} v={view} decision={decision} />
            <UnderstandingLine t={t} />
            <div className="tc-cost-line">
              <span className="tc-label">비용</span>
              <CostLine t={t} />
            </div>
            {t.response_text?.trim() && rawNeeded(view, decision) && <RawResponse text={t.response_text.trim()} />}
          </div>
        ) : (
          <div className="tc-details-body">
            <UnderstandingLine t={t} />
            {(isFinished(t.status) || t.tool_calls > 0) && <ProcessBlock t={t} />}
            <div className="tc-cost-line">
              <span className="tc-label">비용</span>
              <CostLine t={t} />
            </div>
          </div>
        ))}
    </div>
  );
}
