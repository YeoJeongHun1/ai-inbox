import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import {
  announceRead,
  api,
  type ClaimView,
  type PairContext,
  type ReadBatch,
  type ToastAction,
  type Counts,
  type Filter,
  type HookStatus,
  type MustItem,
  type PromptItem,
  type SessionItem,
  type UpdateState,
  type ImageJob,
  type DelegateJob,
  type DelegateAutoStatus,
  type AutoStatus,
} from "./api";
import { fullTime } from "./format";
import { DRAG_HINT, kbd } from "./keys";
import { Sidebar, type SessionAction } from "./components/Sidebar";
import { ChatView } from "./components/ChatView";
import { useShownSession } from "./useShownSession";
import { DocPanel } from "./components/DocPanel";
import { Settings } from "./components/Settings";
import { entryCat, type SettingsCat } from "./settingsIndex";
import { PairDialog, type PairRequest } from "./components/PairDialog";
import { PhoneDialog } from "./components/PhoneDialog";
import { RemoteNoticeHost } from "./components/RemoteNotice";
import { NewTaskDialog } from "./components/NewTaskDialog";
import { ScheduleList } from "./components/ScheduleList";
import { ArchiveView } from "./components/ArchiveView";
import { ClearDialog } from "./components/ClearDialog";
import { SessionTidyDialog } from "./components/SessionTidyDialog";
import { autoLine, badgeText, buttonTitle, type TidyStatus } from "./sessionTidy";
import { HistoryChat } from "./components/HistoryChat";
import { TagManager } from "./components/TagManager";
import { UpdateBar, WhatsNew } from "./components/UpdateBar";
import { PermitOfferBar } from "./components/PermitOfferBar";
import { MustAlert } from "./components/MustAlert";
import { ImageRequestDialog } from "./components/ImageRequestDialog";
import { ImageAutoBar } from "./components/ImageAutoBar";
import { imageBand, isImageKey, type BandItem } from "./imageDelegate";
import { delegateBand, isDelegateKey, DAUTO_TEXT } from "./delegate";
import { DelegateRequestDialog } from "./components/DelegateRequestDialog";
import { DelegateAutoBar } from "./components/DelegateSettings";
import { ALERT, alertItems, closesForMust, coveredBy, nextSeen, type CoverName } from "./attention";
import { ErrorBoundary } from "./components/ErrorBoundary";
import { keepIfSame, keepSameItems } from "./same";
import { listBurst } from "./listBurst";
import "./App.css";
import { quiet } from "./quiet";
import { useQuickKeys } from "./useQuickKeys";
import { notePick, useNoticeOpen } from "./noticeJump";
import { ShortcutSheet } from "./components/ShortcutSheet";
import { PaletteHost } from "./components/PaletteHost";
import type { PaletteCommandId } from "./paletteItems";
import { stepTarget, visibleOrder } from "./shortcuts";
import { COMPOSER_SELECTOR } from "./useQuickKeys";
import { noteSwitch, useCarryWatch } from "./useFocusCarry";

interface ChangedPayload {
  sessions: string[];
  counts: Counts;
  working: boolean;
}

function hookLineOf(h: HookStatus | null, lastAt: string | null): { ok: boolean; text: string } {
  if (!h) return { ok: false, text: "훅 상태 확인 중" };
  if (h.installed_events.length === 0) return { ok: false, text: "훅 미설치 — 설정에서 설치" };
  if (h.stale_command) return { ok: false, text: "훅이 다른 위치의 앱을 가리킴" };
  if (h.missing_events.length) return { ok: false, text: "훅 일부만 설치됨" };
  if (h.wake_missing.length || h.read_missing) return { ok: false, text: "훅 업데이트 필요 — 설정에서 다시 설치" };
  // 허용 확인 훅만 빠진 것은 고장이 아니다(그 판 이전 설치 — 다시 설치하면 앱에서 답할 수 있다). 연결 상태는 그대로 초록
  if (h.permit_missing) return { ok: true, text: lastAt ? `훅 연결됨 · 마지막 ${fullTime(lastAt).slice(11, 16)}` : "훅 연결됨" };
  return { ok: true, text: lastAt ? `훅 연결됨 · 마지막 ${fullTime(lastAt).slice(11, 16)}` : "훅 연결됨" };
}

/** 날짜가 바뀌면(자정 · 잠자기에서 깨어 창을 다시 볼 때) 한 번 다시 그린다 — 목록의 "오늘 시각 → 어제"·대화의 "오늘" 표시.
 *  폴링이 값이 그대로면 상태를 바꾸지 않아, 쉬는 동안에는 이것 말고 다시 그릴 일이 없다 */
function useDay(): string {
  const [day, setDay] = useState(() => new Date().toDateString());
  useEffect(() => {
    const check = () => setDay(new Date().toDateString());
    const now = new Date();
    const next = new Date(now.getFullYear(), now.getMonth(), now.getDate() + 1, 0, 0, 1);
    const t = window.setTimeout(check, next.getTime() - now.getTime());
    window.addEventListener("focus", check);
    document.addEventListener("visibilitychange", check);
    return () => {
      window.clearTimeout(t);
      window.removeEventListener("focus", check);
      document.removeEventListener("visibilitychange", check);
    };
  }, [day]);
  return day;
}

export default function App() {
  const day = useDay();
  const [sessions, setSessions] = useState<SessionItem[]>([]);
  const [filter, setFilter] = useState<Filter>("all");
  const [query, setQuery] = useState("");
  const [selected, setSelected] = useState<string | null>(null);
  /** 대화 칸이 보일 세션 — 처음 여는 세션은 받는 동안 앞 화면을 붙든다(깜빡임 막기 · useShownSession.ts) */
  const chatShown = useShownSession(selected);
  const [openTurn, setOpenTurn] = useState<number | null>(null);
  const [counts, setCounts] = useState<Counts>({ unread: 0, attention: 0, active: 0, kept: 0, undecided: 0 });
  const [chatKey, setChatKey] = useState(0);
  const [docKey, setDocKey] = useState(0);
  const [working, setWorking] = useState(false);
  // 설정 창 — 범주를 정해 열면(이력 찾기의 설정 → AI 요약·검색) 그 범주로, true 면 마지막에 보던 범주로
  const [settings, setSettings] = useState<boolean | SettingsCat>(false);
  /** 설정을 열며 바로 갈 항목(메인 창 띠의 [자동 처리 보기]) */
  const [settingsJump, setSettingsJump] = useState<string | null>(null);
  const [pair, setPair] = useState<PairRequest | null>(null);
  const [phoneOpen, setPhoneOpen] = useState(false);
  const [newTask, setNewTask] = useState(false);
  /** 예약 목록 창 · 걸려 있는/처리 대기 예약 수 */
  const [schedOpen, setSchedOpen] = useState(false);
  const [schedCount, setSchedCount] = useState({ active: 0, held: 0 });
  /** 앱에서 답할 수 있는 훅 요청(허용 확인·질문 도구). 훅 스레드가 바뀌면 알린다 · 10초마다 한 번 더(남은 시간 표시는 화면이 센다) */
  const [prompts, setPrompts] = useState<PromptItem[]>([]);
  const loadPrompts = useCallback(() => {
    api
      .promptList()
      .then((list) => setPrompts(keepIfSame(list)))
      .catch(quiet("훅 요청 목록"));
  }, []);
  useEffect(() => {
    loadPrompts();
    const un = listen("prompts-changed", loadPrompts);
    const t = window.setInterval(loadPrompts, 10_000);
    return () => {
      un.then((f) => f());
      window.clearInterval(t);
    };
  }, [loadPrompts]);
  /** 이미지 위임 — 허용 창(대기 요청)·세션에 전하지 못한 결과. 이미지 스레드가 바뀌면 알린다 · 10초마다 한 번 더 */
  const [imageJobs, setImageJobs] = useState<ImageJob[]>([]);
  const loadImageJobs = useCallback(() => {
    api
      .imageJobs()
      .then((list) => setImageJobs(keepIfSame(list)))
      .catch(quiet("이미지 작업 목록"));
  }, []);
  useEffect(() => {
    loadImageJobs();
    const un = listen("image-jobs-changed", loadImageJobs);
    // 트레이 "이미지 요청 대기 N — 열기": 본 창을 앞으로 가져온 뒤 — 허용 창을 가리는 앱 안 창을 닫는다(허용 창은 맨 위 층이지만 확실히)
    const un2 = listen("image-open", () => {
      closeCoveringRef.current();
      loadImageJobs();
    });
    const t = window.setInterval(loadImageJobs, 10_000);
    return () => {
      un.then((f) => f());
      un2.then((f) => f());
      window.clearInterval(t);
    };
  }, [loadImageJobs]);
  /** 작업 위임(Claude ↔ Codex) — 허용 창·세션에 전하지 못한 결과 · 작업 항상 허용 띠. 위임 스레드가 바뀌면 알린다 · 10초(띠는 30초)마다 한 번 더 */
  const [delegateJobs, setDelegateJobs] = useState<DelegateJob[]>([]);
  const loadDelegateJobs = useCallback(() => {
    api
      .delegateJobs()
      .then((list) => setDelegateJobs(keepIfSame(list)))
      .catch(quiet("작업 위임 목록"));
  }, []);
  const [dautoStatus, setDautoStatus] = useState<DelegateAutoStatus | null>(null);
  const loadDauto = useCallback(() => {
    api
      .delegateAutoStatus()
      .then((s) => setDautoStatus(keepIfSame(s)))
      .catch(quiet("작업 항상 허용 상태"));
  }, []);
  useEffect(() => {
    loadDelegateJobs();
    loadDauto();
    const un = listen("delegate-jobs-changed", loadDelegateJobs);
    const un2 = listen("delegate-open", () => {
      closeCoveringRef.current();
      loadDelegateJobs();
    });
    const un3 = listen("delegate-auto-changed", loadDauto);
    const t = window.setInterval(loadDelegateJobs, 10_000);
    const t2 = window.setInterval(loadDauto, 30_000);
    return () => {
      un.then((f) => f());
      un2.then((f) => f());
      un3.then((f) => f());
      window.clearInterval(t);
      window.clearInterval(t2);
    };
  }, [loadDelegateJobs, loadDauto]);
  /** 이미지 항상 허용 — 켜져 있거나 멈춘 동안 맨 위 띠. 바뀌면(켜기·끄기·멈춤·만료·자동 처리) 알림 · 30초마다 한 번 더 */
  const [autoStatus, setAutoStatus] = useState<AutoStatus | null>(null);
  const loadAuto = useCallback(() => {
    api
      .imageAutoStatus()
      .then((s) => setAutoStatus(keepIfSame(s)))
      .catch(quiet("이미지 항상 허용 상태"));
  }, []);
  useEffect(() => {
    loadAuto();
    const un = listen("image-auto-changed", loadAuto);
    const t = window.setInterval(loadAuto, 30_000);
    return () => {
      un.then((f) => f());
      window.clearInterval(t);
    };
  }, [loadAuto]);
  /** 반드시 답해야 할 사항 — 모든 세션(보관 포함 · 오래된 것 먼저). 목록·훅 요청이 바뀔 때 · 15초마다 */
  const [must, setMust] = useState<MustItem[]>([]);
  /** 목록에서 고른 항목 — 대화의 입력창 위 칸에서 펼친다 */
  const [mustFocus, setMustFocus] = useState<{ key: string; n: number } | null>(null);
  const loadMust = useCallback(() => {
    api
      .mustList()
      .then((list) => setMust(keepIfSame(list)))
      .catch(quiet("반드시 답할 것 목록"));
  }, []);
  /** 메인 화면을 가린 앱 안 창 중 [보기]가 닫는 것을 닫는다(아래에서 채운다 — 창 상태가 이 줄보다 뒤에 선언된다) */
  const closeCoveringRef = useRef<() => void>(() => {});
  /** 그 세션을 열고 그 항목의 답하기 칸으로(목록 요약 · 트레이 메뉴 · 가린 창 위 띠) — 보관·이력 세션이어도 연다.
   *  설정·폰 연결 같은 창이 떠 있으면 닫는다(그 아래 깔린 답하기 칸이 보이게) */
  const openMust = useCallback((sid: string, key: string) => {
    closeCoveringRef.current();
    if (sid !== selectedRef.current) setOpenTurn(null);
    setHistoryChat(false);
    setSelected(sid);
    setMustFocus((f) => ({ key, n: (f?.n ?? 0) + 1 }));
  }, []);
  useEffect(() => {
    loadMust();
    const u1 = listen("prompts-changed", loadMust);
    const u2 = listen("inbox-changed", loadMust);
    // 트레이 메뉴 "반드시 답해야 할 첫 항목 열기"
    const u3 = listen("must-open-first", () => {
      api
        .mustList()
        .then((list) => {
          setMust(keepIfSame(list));
          if (list[0]) openMust(list[0].session_id, list[0].key);
        })
        .catch(quiet("반드시 답할 것 첫 항목 열기"));
    });
    const t = window.setInterval(loadMust, 15_000);
    return () => {
      u1.then((f) => f());
      u2.then((f) => f());
      u3.then((f) => f());
      window.clearInterval(t);
    };
  }, [loadMust, openMust]);
  useEffect(() => {
    const load = () => api.schedCounts().then((c) => setSchedCount(keepIfSame(c))).catch(quiet("예약 수"));
    load();
    const un = listen("sched-changed", load);
    const t = setInterval(load, 60_000);
    return () => {
      clearInterval(t);
      un.then((f) => f());
    };
  }, []);
  const [archive, setArchive] = useState(false);
  /** 대화 이력 찾기(검색 모드 채팅)를 메인에 띄웠나 */
  const [historyChat, setHistoryChat] = useState(false);
  /** 요청 태그 관리 창 */
  const [tagMgr, setTagMgr] = useState(false);
  /** /clear 로 끝난 대화 결정 창 */
  const [clearDlg, setClearDlg] = useState<{ onlyUndecided: boolean } | null>(null);
  /** 방금 띄운 새 작업(짧은 ID) — 목록에 나타나면 연다 */
  const openWhenListed = useRef<{ short: string; until: number } | null>(null);
  const [phone, setPhone] = useState<{ devices: number; online: number } | null>(null);
  const [relayUpgrade, setRelayUpgrade] = useState<string | null>(null);
  const [upd, setUpd] = useState<UpdateState | null>(null);
  const [updProgress, setUpdProgress] = useState<{ done: number; total: number | null } | null>(null);
  const [whatsNew, setWhatsNew] = useState<{ version: string; notes: string } | null>(null);
  const loadUpdate = useCallback(() => {
    api
      .updateState()
      .then((u) => {
        setUpd(u);
        if (u.whats_new) setWhatsNew((cur) => cur ?? { version: u.current, notes: u.whats_new! });
      })
      .catch(() => setUpd(null));
  }, []);
  useEffect(() => {
    loadUpdate();
    const u1 = listen("update-available", loadUpdate);
    const u2 = listen("update-installed", loadUpdate);
    const u3 = listen<{ done: number; total: number | null }>("update-progress", (e) => setUpdProgress(e.payload));
    return () => {
      u1.then((f) => f());
      u2.then((f) => f());
      u3.then((f) => f());
    };
  }, [loadUpdate]);
  // 폰 상태 5초 폴링 — 값이 그대로면 상태를 바꾸지 않는다(새 객체를 넣으면 쉬는 동안에도 5초마다 앱 전체가 다시 그려졌다)
  useEffect(() => {
    const load = () =>
      api
        .relayStatus()
        .then((s) => {
          setPhone(keepIfSame({ devices: s.devices.length, online: s.enabled ? s.status.phones_online : 0 }));
          setRelayUpgrade(s.enabled && s.status.state === "upgrade" ? s.status.error : null);
        })
        .catch(() => setPhone(null));
    load();
    const t = window.setInterval(load, 5000);
    return () => window.clearInterval(t);
  }, []);
  const [hooks, setHooks] = useState<HookStatus | null>(null);
  const [hookLast, setHookLast] = useState<string | null>(null);
  const [toastMsg, setToastMsg] = useState<{ msg: string; action?: ToastAction } | null>(null);
  const searchRef = useRef<HTMLInputElement>(null);
  const selectedRef = useRef<string | null>(null);
  selectedRef.current = selected;
  const listTimer = useRef<number | undefined>(undefined);

  const toast = useCallback((msg: string, action?: ToastAction) => {
    const t = { msg, action };
    setToastMsg(t);
    window.setTimeout(() => setToastMsg((cur) => (cur === t ? null : cur)), action ? 7000 : 2200);
  }, []);

  /** 목록 받기 차례 — 겹친 호출 중 늦게 끝난 옛 결과가 새 결과를 덮지 않게 마지막 호출의 결과만 쓴다 */
  const listSeq = useRef(0);
  const loadList = useCallback(async () => {
    const seq = ++listSeq.current;
    const [list, c] = await Promise.all([api.listSessions(filter, query), api.counts()]);
    if (seq !== listSeq.current) return;
    // 그대로인 세션 줄은 앞의 객체를 다시 쓴다(memo 로 감싼 줄이 바뀐 것만 다시 그리게) · 개수도 같으면 그대로
    setSessions((prev) => keepSameItems(prev, list, (s) => s.id));
    setCounts(keepIfSame(c));
    const want = openWhenListed.current;
    const hit = want && Date.now() < want.until ? list.find((x) => x.id.startsWith(`${want.short}-`)) : undefined;
    if (hit) {
      openWhenListed.current = null;
      setOpenTurn(null);
      setSelected(hit.id);
    } else {
      setSelected((cur) => cur ?? list[0]?.id ?? null);
    }
  }, [filter, query]);

  useEffect(() => {
    window.clearTimeout(listTimer.current);
    listTimer.current = window.setTimeout(loadList, query ? 180 : 0);
  }, [loadList, query]);

  const refreshHooks = useCallback(() => {
    api
      .hookStatus()
      .then((h) => setHooks(keepIfSame(h)))
      .catch(() => setHooks(null));
    api.appInfo().then((i) => setHookLast(i.hook_last_at));
  }, []);
  useEffect(refreshHooks, [refreshHooks]);

  /** 세션 정리(0.13.0) — 대화상자 · 상태(버튼 배지·자동 정리 방식). 하루 한 번 확인·적용 뒤 수집 스레드가 알린다 */
  const [tidyOpen, setTidyOpen] = useState(false);
  /** 계정 알림·등록 확인 창(RemoteNoticeHost)이 떠 있나 — 가림 판정에만 쓴다 */
  const [noticeOpen, setNoticeOpen] = useState(false);
  const [tidySt, setTidySt] = useState<TidyStatus | null>(null);
  useEffect(() => {
    api
      .sessionTidyStatus(false)
      .then((st) => setTidySt(keepIfSame(st)))
      .catch(quiet("세션 정리 상태"));
    const u1 = listen<TidyStatus>("session-tidy", (e) => setTidySt(keepIfSame(e.payload)));
    // 권장 항목 자동 보관(설정에서 켰을 때만) — 알림 한 줄 + 되돌리기
    // 보이는 세션과 목록에 나오지 않는 빈 세션을 나눠 적는다
    const u2 = listen<{ n: number; visible?: number; empty?: number }>("session-tidy-auto", (e) => {
      if (e.payload.n <= 0) return;
      const empty = e.payload.empty ?? 0;
      toast(autoLine(e.payload.visible ?? e.payload.n - empty, empty), {
        label: "되돌리기",
        run: async () => {
          const r = await api.sessionTidyUndo();
          toast(r.restored > 0 ? `${r.restored}개를 목록으로 되돌렸습니다` : "되돌릴 정리가 없습니다");
        },
      });
    });
    return () => {
      u1.then((f) => f());
      u2.then((f) => f());
    };
  }, [toast]);

  // 수집 스레드가 바뀐 세션을 알려 준다 — 목록은 첫 신호에 바로, 이어지는 신호는 250ms 창으로 묶어 끝에 한 번(listBurst.ts)
  const loadListRef = useRef(loadList);
  loadListRef.current = loadList;
  const changedList = useMemo(
    () =>
      listBurst(() => void loadListRef.current(), 250, {
        set: (fn, ms) => window.setTimeout(fn, ms),
        clear: (id) => window.clearTimeout(id),
      }),
    [],
  );
  useEffect(() => () => changedList.cancel(), [changedList]);
  useEffect(() => {
    const un1 = listen<ChangedPayload>("inbox-changed", (e) => {
      setWorking(e.payload.working);
      changedList.fire();
      const sel = selectedRef.current;
      if (!e.payload.sessions.length || (sel && e.payload.sessions.includes(sel))) {
        setChatKey((k) => k + 1);
        setDocKey((k) => k + 1);
      }
    });
    const un2 = listen<Counts>("inbox-counts", (e) => setCounts(keepIfSame(e.payload)));
    // 폰이 연결을 청하면 허용 창 · QR 기기가 계정 기기로 바꾸기를 청해도 같은 창(0.12.0)
    const un3 = listen<{ name: string; sas: string; ctx: PairContext | null }>("relay-pair", (e) =>
      setPair({ mode: "pair", name: e.payload.name, sas: e.payload.sas, ctx: e.payload.ctx ?? null }),
    );
    const un6 = listen<ClaimView>("relay-claim", (e) => setPair({ mode: "claim", claim: e.payload }));
    const un4 = listen("open-phone", () => setPhoneOpen(true));
    // /clear 로 세션이 끝났다 — 기본 처리(설정)를 알리고 이력으로 남길지 묻는다
    const un5 = listen<{ count: number; default: string }>("clear-detected", (e) => {
      const d = e.payload.default;
      const msg =
        d === "keep"
          ? `/clear 된 대화 ${e.payload.count}개를 이력으로 보관했습니다`
          : d === "ask"
            ? `/clear 된 대화 ${e.payload.count}개 — 이력으로 남길지 정해 주세요(정할 때까지 지우지 않습니다)`
            : `/clear 된 대화 ${e.payload.count}개는 삭제 예약됩니다 — 이력으로 남길까요?`;
      toast(msg, { label: "정하기", run: () => setClearDlg({ onlyUndecided: true }) });
    });
    const hookTimer = window.setInterval(() => api.appInfo().then((i) => setHookLast(i.hook_last_at)), 30_000);
    return () => {
      un1.then((f) => f());
      un2.then((f) => f());
      un3.then((f) => f());
      un4.then((f) => f());
      un5.then((f) => f());
      un6.then((f) => f());
      window.clearInterval(hookTimer);
    };
  }, [changedList, toast]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && e.shiftKey && e.key.toLowerCase() === "h") {
        e.preventDefault();
        setHistoryChat((v) => !v);
        return;
      }
      if ((e.metaKey || e.ctrlKey) && e.shiftKey && e.key.toLowerCase() === "f") {
        e.preventDefault();
        setArchive(true);
        return;
      }
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "f") {
        e.preventDefault();
        searchRef.current?.focus();
        searchRef.current?.select();
      }
      if ((e.metaKey || e.ctrlKey) && e.key === ",") {
        e.preventDefault();
        setSettings(true);
      }
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "n") {
        e.preventDefault();
        setNewTask(true);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  const onRead = useCallback(() => {
    window.clearTimeout(listTimer.current);
    listTimer.current = window.setTimeout(loadList, 120);
  }, [loadList]);

  // ── 앱 안 창이 메인 화면을 가린 동안의 알림(attention.ts) ──
  // 카드·"반드시 답해야 합니다" 표시는 창의 스크림 아래에 깔린다 → 새로 온 항목은 창 위 띠로, OS 알림은 가린 동안 건너뛰지 않게 Rust 에 알린다
  const covers = coveredBy({
    settings: !!settings,
    phone: phoneOpen,
    sched: schedOpen,
    archive,
    tagMgr,
    tidy: tidyOpen,
    clear: !!clearDlg,
    newTask,
    whatsNew: !!whatsNew,
    pair: !!pair,
    notice: noticeOpen,
  });
  const covered = covers.length > 0;
  useEffect(() => {
    api.uiCovered(covered).catch(quiet("앱 안 창 가림 알림"));
  }, [covered]);
  // 가림이 바뀐 그 렌더에서 "이미 본" 항목을 고친다(효과로 미루면 창을 연 첫 화면에 띠가 한 번 깜박인다)
  const [seenState, setSeenState] = useState<{ covered: boolean; seen: Set<string> }>({ covered: false, seen: new Set() });
  // 띠 항목 = 반드시 답해야 할 사항 + 이미지 위임 허용 창 대기(허용 창은 맨 위 층에 뜨지만, 가린 창 위 띠에도 올려 놓치지 않게)
  const band: BandItem[] = [...must, ...imageBand(imageJobs), ...delegateBand(delegateJobs)];
  if (seenState.covered !== covered) setSeenState({ covered, seen: nextSeen(seenState.covered, covered, band, seenState.seen) });
  const alerts = alertItems(covered, band, seenState.seen);
  const closers: Record<CoverName, () => void> = {
    settings: () => {
      setSettings(false);
      loadUpdate();
    },
    phone: () => setPhoneOpen(false),
    sched: () => setSchedOpen(false),
    archive: () => setArchive(false),
    tagMgr: () => setTagMgr(false),
    tidy: () => setTidyOpen(false),
    clear: () => setClearDlg(null),
    whatsNew: () => {
      api.updateAck();
      setWhatsNew(null);
    },
    newTask: () => {},
    pair: () => {},
    notice: () => {},
  };
  closeCoveringRef.current = () => {
    for (const n of covers) if (closesForMust(n)) closers[n]();
    if (covers.includes("newTask")) toast(ALERT.newTaskOpen);
  };
  const alertLater = () => setSeenState((s) => ({ ...s, seen: new Set([...s.seen, ...alerts.map((a) => a.key)]) }));
  const alertOpen = () => {
    const first = alerts[0];
    if (!first) return;
    alertLater();
    // 이미지 요청: 가린 창만 닫는다 — 허용 창이 그 위에 그대로 있다
    if (isImageKey(first.key) || isDelegateKey(first.key)) closeCoveringRef.current();
    else openMust(first.session_id, first.key);
  };

  const onDocChanged = useCallback(() => {
    onRead();
    setChatKey((k) => k + 1);
  }, [onRead]);

  // 사이드바(memo)에 넘기는 것은 늘 같은 함수로 — 그래야 앱의 다른 상태가 바뀔 때 목록을 다시 그리지 않는다
  const select = useCallback((id: string) => {
    notePick();
    noteSwitch(selectedRef.current, id); // 입력칸에서 바꾸면 새 세션의 입력칸으로 초점을 옮긴다(useFocusCarry)
    if (id !== selectedRef.current) setOpenTurn(null);
    setHistoryChat(false);
    setSelected(id);
  }, []);

  // 빠른 전환(⌘1~9 · ⌘[ ⌘] · ⌘L)·단축키 도움말(?) · 알림 뒤 앱으로 오면 그 세션(가린 창은 [보기]처럼 닫는다)
  const [keysOpen, setKeysOpen] = useState(false);
  const openKeys = useCallback(() => setKeysOpen(true), []);
  const closeKeys = useCallback(() => setKeysOpen(false), []);
  const [paletteOpen, setPaletteOpen] = useState(false);
  const openPalette = useCallback(() => setPaletteOpen(true), []);
  const closePalette = useCallback(() => setPaletteOpen(false), []);
  useQuickKeys({ sessions, selected, onSelect: select, onHelp: openKeys, onPalette: openPalette });
  useCarryWatch();
  useNoticeOpen(
    (t) => {
      closeCoveringRef.current();
      select(t.session_id);
    },
    () => selectedRef.current,
  );

  const onGone = useCallback(() => {
    setSelected(null);
    setOpenTurn(null);
    toast("이 세션은 기록에서 지워졌습니다");
    onRead();
  }, [toast, onRead]);

  /** 지운 세션을 보고 있었으면 닫는다(목록을 다시 읽으면 첫 세션이 열린다) */
  const forgetSessions = useCallback(
    (ids: string[]) => {
      if (selectedRef.current && ids.includes(selectedRef.current)) {
        setSelected(null);
        setOpenTurn(null);
      }
      onRead();
    },
    [onRead],
  );

  /** 모두 읽음(세션 하나 또는 전부) — 되돌리기 버튼이 달린 알림을 띄운다 */
  const readAll = useCallback(
    async (sessionId: string | null, label: string) => {
      const b: ReadBatch = await api.markSessionRead(sessionId);
      announceRead(b.ids, b.at);
      setChatKey((k) => k + 1);
      onRead();
      if (!b.ids.length) return;
      toast(`${label} — 안 읽은 결과 ${b.ids.length}개를 읽음으로 표시했습니다`, {
        label: "되돌리기",
        run: async () => {
          await api.restoreUnread(b);
          announceRead(b.ids, null);
          setChatKey((k) => k + 1);
          onRead();
        },
      });
    },
    [onRead, toast],
  );

  const sessionsRef = useRef(sessions);
  sessionsRef.current = sessions;
  const onSessionAction = useCallback(async (id: string, a: SessionAction) => {
    try {
      if (a === "pin" || a === "unpin") await api.setPinned(id, a === "pin");
      else if (a === "read") {
        await readAll(id, sessionsRef.current.find((s) => s.id === id)?.name ?? "세션");
        return;
      }
      else if (a === "archive") {
        await api.setHidden(id, true);
        toast(`보관했습니다 — 기록(${kbd("⌘⇧F")}) › 세션 › 보관함에서 되돌릴 수 있습니다`);
      } else if (a === "delete") {
        const { deleted } = await api.archiveDeleteSessions([id]);
        if (deleted.length) {
          toast("기록에서 지웠습니다");
          forgetSessions(deleted);
        } else {
          toast("작업 중이거나 보낼 말이 남은 세션은 끝난 뒤에 지울 수 있습니다");
        }
        return;
      }
      if (id === selectedRef.current) setChatKey((k) => k + 1);
      onRead();
    } catch (e) {
      toast(String(e));
    }
  }, [readAll, toast, forgetSessions, onRead]);

  const hookLine = useMemo(() => hookLineOf(hooks, hookLast), [hooks, hookLast]);
  const openSettings = useCallback(() => setSettings(true), []);
  // "훅 끊김" 줄 → 마지막에 보던 범주가 아니라 Claude Code 훅 카드로 바로(사이드바 memo 에 같은 함수로)
  const openHooks = useCallback(() => {
    setSettingsJump("hooks");
    setSettings("agents");
  }, []);
  const openPhone = useCallback(() => setPhoneOpen(true), []);
  const openNewTask = useCallback(() => setNewTask(true), []);
  const openArchive = useCallback(() => setArchive(true), []);
  const openTidy = useCallback(() => setTidyOpen(true), []);
  const readAllSessions = useCallback(() => readAll(null, "모든 세션").catch((e) => toast(String(e))), [readAll, toast]);
  const toggleHistoryChat = useCallback(() => setHistoryChat((v) => !v), []);
  const openSched = useCallback(() => setSchedOpen(true), []);
  const openDecide = useCallback(() => setClearDlg({ onlyUndecided: true }), []);
  const banner = useMemo(
    () => (
      <>
        <UpdateBar state={upd} relayUpgrade={relayUpgrade} progress={updProgress} onChanged={loadUpdate} toast={toast} />
        <PermitOfferBar toast={toast} onChanged={refreshHooks} />
      </>
    ),
    [upd, relayUpgrade, updProgress, loadUpdate, toast, refreshHooks],
  );

  return (
    <div className={`app ${openTurn ? "with-doc" : ""}`}>
      {/* 칸마다 렌더 오류를 그 칸에서 막는다(ErrorBoundary) — 한 칸이 깨져도 나머지는 그대로 */}
      <ErrorBoundary where="sidebar" kind="pane">
      <Sidebar
        toast={toast}
        sessions={sessions}
        filter={filter}
        onFilter={setFilter}
        query={query}
        onQuery={setQuery}
        selectedId={selected}
        onSelect={select}
        counts={counts}
        working={working}
        hookLine={hookLine}
        onSettings={openSettings}
        onHooks={openHooks}
        phone={phone}
        onPhone={openPhone}
        onNewTask={openNewTask}
        onArchive={openArchive}
        banner={banner}
        onSessionAction={onSessionAction}
        onTidy={openTidy}
        tidyBadge={badgeText(tidySt)}
        tidyTitle={buttonTitle(tidySt)}
        onReadAll={readAllSessions}
        onHistoryChat={toggleHistoryChat}
        historyChatOpen={historyChat}
        sched={schedCount}
        must={must}
        onOpenMust={openMust}
        onSched={openSched}
        onDecide={openDecide}
        searchRef={searchRef}
        day={day}
      />
      </ErrorBoundary>

      {historyChat ? (
        <ErrorBoundary key="history" where="history" kind="chat">
        <HistoryChat
          onSettings={() => setSettings("ai")}
          toast={toast}
          onOpenTurn={(sid, turnId) => {
            // 이력 보관 세션은 이력 탭에서만 보이므로 목록 필터를 맞춰 준다
            setQuery("");
            setHistoryChat(false);
            setSelected(sid);
            setOpenTurn(turnId);
          }}
        />
        </ErrorBoundary>
      ) : selected && chatShown.shown ? (
        <ErrorBoundary key={chatShown.shown} where="chat" kind="chat">
        <ChatView
          key={chatShown.shown}
          sessionId={chatShown.shown}
          holding={chatShown.holding}
          refreshKey={chatKey}
          openTurnId={openTurn}
          onOpenTurn={setOpenTurn}
          onRead={onRead}
          onReadAll={readAll}
          toast={toast}
          onGone={onGone}
          onManageTags={() => setTagMgr(true)}
          prompts={prompts.filter((p) => p.session_id === chatShown.shown)}
          onPromptsChanged={loadPrompts}
          mustFocus={mustFocus && must.some((m) => m.key === mustFocus.key && m.session_id === chatShown.shown) ? mustFocus : null}
          onMustChanged={loadMust}
          onOpenSession={select}
        />
        </ErrorBoundary>
      ) : (
        <section className="chat empty">
          <header className="chat-head drag-bar" data-tauri-drag-region="deep" title={DRAG_HINT} />
          <p>{working ? "대화 기록을 모으는 중입니다…" : "왼쪽에서 세션을 고르세요."}</p>
        </section>
      )}

      {openTurn && (
        <ErrorBoundary key={openTurn} where="doc" kind="doc" onClose={() => setOpenTurn(null)}>
        <DocPanel
          turnId={openTurn}
          refreshKey={docKey}
          onClose={() => setOpenTurn(null)}
          onNavigate={setOpenTurn}
          onChanged={onDocChanged}
          toast={toast}
        />
        </ErrorBoundary>
      )}

      {settings && (
        <ErrorBoundary
          where="settings"
          kind="modal"
          onClose={() => {
            setSettings(false);
            setSettingsJump(null);
            loadUpdate();
          }}
        >
        <Settings
          initialCat={settings === true ? undefined : settings}
          initialJump={settingsJump ?? undefined}
          onClose={() => {
            setSettings(false);
            setSettingsJump(null);
            loadUpdate();
          }}
          onHooksChanged={() => refreshHooks()}
          onTags={() => {
            setSettings(false);
            setTagMgr(true);
          }}
          toast={toast}
        />
        </ErrorBoundary>
      )}
      {tagMgr && (
        <ErrorBoundary where="tags" kind="modal" onClose={closers.tagMgr}>
          <TagManager onClose={() => setTagMgr(false)} toast={toast} onChanged={onDocChanged} />
        </ErrorBoundary>
      )}
      {tidyOpen && (
        <ErrorBoundary where="tidy" kind="modal" onClose={closers.tidy}>
        <SessionTidyDialog
          onClose={() => setTidyOpen(false)}
          onChanged={() => onRead()}
          onSettings={() => {
            setTidyOpen(false);
            setSettings("history");
          }}
          toast={toast}
        />
        </ErrorBoundary>
      )}
      {clearDlg && (
        <ErrorBoundary where="clear" kind="modal" onClose={closers.clear}>
          <ClearDialog onlyUndecided={clearDlg.onlyUndecided} onClose={() => setClearDlg(null)} onChanged={onDocChanged} toast={toast} />
        </ErrorBoundary>
      )}
      {schedOpen && (
        <ErrorBoundary where="sched" kind="modal" onClose={closers.sched}>
          <ScheduleList toast={toast} onClose={() => setSchedOpen(false)} onOpenSession={(sid) => (setQuery(""), setFilter("all"), select(sid))} />
        </ErrorBoundary>
      )}
      {phoneOpen && (
        <ErrorBoundary where="phone" kind="modal" onClose={closers.phone}>
          <PhoneDialog
            onClose={() => setPhoneOpen(false)}
            toast={toast}
            onGo={(id) => {
              // [폰] 창의 "폰 권한 설정…" 등 — 창을 닫고 설정의 그 항목으로
              setPhoneOpen(false);
              setSettingsJump(id);
              setSettings(entryCat(id) ?? true);
            }}
          />
        </ErrorBoundary>
      )}
      {archive && (
        <ErrorBoundary where="archive" kind="modal" onClose={closers.archive}>
        <ArchiveView
          toast={toast}
          onClose={() => setArchive(false)}
          onSessionsDeleted={forgetSessions}
          onOpenTurn={(sid, turnId) => {
            setQuery("");
            setFilter("all");
            setSelected(sid);
            setOpenTurn(turnId);
          }}
        />
        </ErrorBoundary>
      )}
      {newTask && (
        <ErrorBoundary where="new-task" kind="modal" onClose={() => setNewTask(false)}>
        <NewTaskDialog
          toast={toast}
          onClose={() => setNewTask(false)}
          onStarted={(short) => {
            setNewTask(false);
            openWhenListed.current = { short, until: Date.now() + 60_000 };
            setQuery("");
            setFilter("all");
            toast("백그라운드에서 시작했습니다 — 곧 목록에 나타납니다");
            loadList();
          }}
        />
        </ErrorBoundary>
      )}
      {keysOpen && (
        <ErrorBoundary where="keys" kind="modal" onClose={closeKeys}>
          <ShortcutSheet onClose={closeKeys} />
        </ErrorBoundary>
      )}
      {/* ⌘K 명령 팔레트 — 실행 표는 명령 id 마다 하나(빠지면 타입 검사가 막는다) */}
      {paletteOpen && (
        <ErrorBoundary where="palette" kind="modal" onClose={closePalette}>
          <PaletteHost
            sessions={sessions}
            selected={selected}
            onClose={closePalette}
            onSelect={select}
            onSetting={(id, cat) => {
              setSettingsJump(id);
              setSettings(cat);
            }}
            onBody={(q) => {
              setFilter("all");
              setQuery(q);
              searchRef.current?.focus();
            }}
            commands={((): Record<PaletteCommandId, () => void> => {
              const step = (dir: -1 | 1) => {
                const id = stepTarget(visibleOrder(sessions), selected, dir);
                if (id) select(id);
              };
              const act = (a: SessionAction) => () => selected && onSessionAction(selected, a);
              const list = (f: Filter) => () => setFilter(f);
              return {
                "new-task": openNewTask,
                find: () => (searchRef.current?.focus(), searchRef.current?.select()),
                archive: openArchive,
                "history-chat": () => setHistoryChat(true),
                settings: openSettings,
                keys: openKeys,
                "focus-input": () => document.querySelector<HTMLTextAreaElement>(COMPOSER_SELECTOR)?.focus(),
                prev: () => step(-1),
                next: () => step(1),
                "read-all": readAllSessions,
                tidy: openTidy,
                sched: openSched,
                phone: openPhone,
                tags: () => setTagMgr(true),
                decide: openDecide,
                "filter-all": list("all"),
                "filter-unread": list("unread"),
                "filter-attention": list("attention"),
                "filter-active": list("active"),
                "filter-history": list("history"),
                "session-pin": act("pin"),
                "session-unpin": act("unpin"),
                "session-read": act("read"),
                "session-archive": act("archive"),
              };
            })()}
          />
        </ErrorBoundary>
      )}
      {/* 허용 창·계정 알림(등록 확인)은 답이 필요한 창 — 위의 어떤 창이 떠 있어도 그 위에 그린다(TopLayer · .modal-back.urgent) */}
      {/* 허용 창이 렌더 오류를 내면 그 창만 오류 자리로(닫으면 접고, 요청 목록이 바뀌면 다시 그려 본다) */}
      {pair && (
        <ErrorBoundary where="pair" kind="modal" onClose={() => setPair(null)}>
          <PairDialog req={pair} onDone={() => setPair(null)} toast={toast} />
        </ErrorBoundary>
      )}
      {/* 이미지 위임 허용 창 — 기기 연결 허용 창이 떠 있는 동안에는 그 뒤에 */}
      {!pair && (
        <ErrorBoundary where="image-request" kind="modal" resetKey={imageJobs}>
          <ImageRequestDialog jobs={imageJobs} toast={toast} onChanged={loadImageJobs} />
        </ErrorBoundary>
      )}
      {/* 작업 위임 허용 창 — 이미지 허용 창이 떠 있는 동안에는 그 뒤에(한 번에 하나씩 답한다) */}
      {!pair && !imageJobs.some((j) => j.state === "pending" || j.notify === "held") && (
        <ErrorBoundary where="delegate-request" kind="modal" resetKey={delegateJobs}>
          <DelegateRequestDialog jobs={delegateJobs} toast={toast} onChanged={loadDelegateJobs} />
        </ErrorBoundary>
      )}
      {/* 허용 창이 떠 있는 동안에는 숨겨 두었다가 그 뒤에 띄운다(그동안 온 알림·보안 기록을 잃지 않게 늘 붙여 둔다) */}
      <ErrorBoundary where="remote-notice" kind="modal">
        <RemoteNoticeHost toast={(m) => toast(m)} hidden={!!pair} onOpenChange={setNoticeOpen} />
      </ErrorBoundary>
      {/* 이미지 항상 허용 — 켜져 있는 동안 늘 맨 위(끄기는 확인 없이 바로) */}
      <ImageAutoBar
        status={autoStatus}
        onOff={() =>
          api
            .imageAutoDisable()
            .then((s) => {
              setAutoStatus(s);
              toast("이미지 항상 허용을 껐습니다 — 새 요청은 다시 허용 창으로 갑니다");
            })
            .catch((e) => toast(String(e)))
        }
        onOpen={() => {
          setSettingsJump("image-auto");
          setSettings("delegate");
        }}
      />
      {/* 작업 항상 허용 — 켜져 있는 동안 늘 맨 위(이미지 띠가 있으면 그 아래 · 끄기는 확인 없이 바로) */}
      <DelegateAutoBar
        status={dautoStatus}
        onOff={() =>
          api
            .delegateAutoDisable()
            .then((s) => {
              setDautoStatus(s);
              toast(DAUTO_TEXT.disabled);
            })
            .catch((e) => toast(String(e)))
        }
        onOpen={() => {
          setSettingsJump("delegate-auto");
          setSettings("delegate");
        }}
      />
      {/* 앱 안 창이 가린 동안 새로 온 "반드시 답해야 할" 요청 — 모든 창 위 맨 윗줄 */}
      <MustAlert items={alerts} onOpen={alertOpen} onLater={alertLater} />
      {whatsNew && (
        <WhatsNew
          version={whatsNew.version}
          notes={whatsNew.notes}
          onClose={() => {
            api.updateAck();
            setWhatsNew(null);
          }}
        />
      )}
      {toastMsg && (
        <div className="toast" role="status">
          <span>{toastMsg.msg}</span>
          {toastMsg.action && (
            <button
              className="toast-action"
              onClick={() => {
                const a = toastMsg.action!;
                setToastMsg(null);
                Promise.resolve(a.run()).catch((e) => toast(String(e)));
              }}
            >
              {toastMsg.action.label}
            </button>
          )}
        </div>
      )}
    </div>
  );
}
