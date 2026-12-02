import { Fragment, useCallback, useEffect, useMemo, useRef, useState, type KeyboardEvent as ReactKeyboardEvent, type ReactNode } from "react";
import { disable, enable, isEnabled } from "@tauri-apps/plugin-autostart";
import { writeText } from "@tauri-apps/plugin-clipboard-manager";
import { listen } from "@tauri-apps/api/event";
import { ArrowLeftRight, BadgeCheck, Bell, CircleUserRound, Clock, Copy, Eraser, Info, KeyRound, MessageSquareText, Plug, Search, Smartphone, Sparkles, X, type LucideIcon } from "lucide-react";
import {
  api,
  type AppInfo,
  type AutoStatus,
  type CodexStatus,
  type HookStatus,
  type IdeExtRow,
  type ImageInstall,
  type PromptAlwaysPhone,
  type RelayKey,
  type RelayOffer,
  type RelayStatus,
  type UpdateState,
} from "../api";
import { ImageAutoDialog } from "./ImageAutoDialog";
import { AUTO_TEXT, STATE_LABEL, statusLine } from "../imageAuto";
import { LOOSE_TEXT, limitsOf, pickToDialog } from "../loose";
import { quiet } from "../quiet";
import { LimitFields, LooseList, PersistNote } from "./LooseFields";
import { fullTime, nativePath } from "../format";
import { kbd } from "../keys";
import { SETTINGS_BLOCKS, SETTINGS_CATS, SETTINGS_ENTRIES, validCat, type BlockId, type SettingsCat, type SettingsEntry } from "../settingsIndex";
import { flatHits, lateDownIsClick, searchSettings, type Segment } from "../settingsSearch";
import { CopyReport, localBuild, useAbout } from "./About";
import { ClearSection, DigestSection, HistorySection, ScheduleSection } from "./ClearSettings";
import { AccountSection } from "./AccountSection";
import { LoginSection } from "./LoginSection";
import { DeviceList } from "./DeviceList";
import { PairPanel } from "./PairPanel";
import { P2pSwitch } from "./P2pSwitch";
import { Note } from "./Note";
import { SessionTidySettings } from "./SessionTidyDialog";
import { UsageSettings } from "./UsageMeter";
import { DelegateSection } from "./DelegateSettings";
import { SkillsSection } from "./SkillsSection";
import { CliPrefsSection } from "./CliPrefsSection";
import { ONESHOT_CHOICES, ONESHOT_CLAUDE_KEY, ONESHOT_CODEX_KEY, oneShotToast, oneShotValue } from "../oneshot";
import { GoLink, PermLine, onOff } from "./SetLinks";
import { OfflineBand, useOffline } from "./OfflineBand";
import { shouldAutoOffer } from "../offline";
import { settleScrollTo } from "../settleScroll";
import { useImeEnter } from "../useImeEnter";
import { ThemeSection } from "./ThemeSection";
import { TerminalAppSection } from "./TerminalOpen";

interface Props {
  onClose: () => void;
  onHooksChanged: (s: HookStatus) => void;
  /** 요청 태그 관리 창을 연다 */
  onTags: () => void;
  toast: (msg: string) => void;
  /** 이 범주로 연다(없으면 마지막에 보던 범주) — 이력 찾기의 설정 버튼은 "AI 요약·검색" */
  initialCat?: SettingsCat;
  /** 열자마자 이 항목(`SETTINGS_ENTRIES` 의 id)으로 — 예: 메인 창 띠의 [자동 처리 보기] → `image-auto` */
  initialJump?: string;
}

const NOTIFY_MIN = [0, 30, 60, 120, 300];
const BACKFILL = [1, 3, 7, 14, 30];
/** 허용 확인·질문 대기(초) 선택지는 앱 정보(`info.prompt_wait_*_choices`)로 받는다 — 검증·훅 상한·문서와 같은 Rust 상수 한 곳 */
const secLabel = (s: number) => (s === 0 ? "기다리지 않음(바로 터미널 창)" : s < 60 ? `${s}초` : s < 3600 ? `${s / 60}분` : `${s / 3600}시간`);
/** 설정 화면 안내 — 사용자가 훅을 설치하기 전에 읽는 문장 */
const PERMIT_NOTE = "허용 확인 창을 앱에서 볼 수 있게 됩니다. 앱이 꺼져 있거나 답이 없으면 기존 확인 창이 그대로 뜹니다";

const CAT_KEY = "ai-inbox.settings-cat";
const CAT_ICON: Record<SettingsCat, LucideIcon> = {
  general: Bell,
  agents: Plug,
  permit: BadgeCheck,
  delegate: ArrowLeftRight,
  skills: Sparkles,
  phone: Smartphone,
  phoneperm: KeyRound,
  login: CircleUserRound,
  history: Eraser,
  schedule: Clock,
  ai: MessageSquareText,
  about: Info,
};
const CAT_ORDER = SETTINGS_CATS.map((c) => c.id);
const CAT_LABELS = Object.fromEntries(SETTINGS_CATS.map((c) => [c.id, c.label])) as Record<SettingsCat, string>;
/** 화면 표기 — 단축키는 OS 에 맞게(⌘ → Ctrl+) */
const ENTRIES: SettingsEntry[] = SETTINGS_ENTRIES.map((e) => ({ ...e, title: kbd(e.title), desc: kbd(e.desc) }));

/** 마지막에 보던 범주 — 없어진 범주(예: 옛 「태그」)·저장소를 못 쓰면 「일반」 */
function loadCat(): SettingsCat {
  try {
    return validCat(localStorage.getItem(CAT_KEY));
  } catch {
    return "general";
  }
}

function Marked({ segs }: { segs: Segment[] }) {
  return (
    <>
      {segs.map((s, i) => (s.hit ? <mark key={i}>{s.text}</mark> : <span key={i}>{s.text}</span>))}
    </>
  );
}

/** 폰별 "항상 허용" 범위 — 0 끔 · 1 이 세션 동안만 · 2 설정에 저장·모드 바꾸기까지 · 3 모두(기본 — 넓은 규칙·auto·bypass·dontAsk·저장되는 모드·cliArg·위험 등급 C 까지).
 * 이 세션 동안만이 아닌 것은 폰에서 원문 전체 + 3초 뒤 확인, 넓은 단계는 항목마다 경고 한 줄. 값은 폰 권한 범주(`usePhonePerm`)가 읽고 바꾼다 */
function AlwaysPhones({ phones, err, onSet }: { phones: PromptAlwaysPhone[] | null; err: string | null; onSet: (pid: string, scope: number) => void }) {
  if (!phones) return null;
  const able = phones.filter((p) => p.eligible);
  return (
    <div className="set-sub" data-set-id="prompts-always-phone">
      <p className="set-note small">
        폰에서 고를 수 있는 "항상 허용" 범위(기기 관리 권한이 있는 폰마다 · 기본 "모두"). 이 세션 동안만인 규칙·폴더는 "이 세션만"부터, 설정 파일에 저장되는 규칙과 이 세션의 모드 바꾸기는
        "저장까지"부터, 넓은 규칙(도구 전체 · 와일드카드만 · 홈·루트 폴더) · auto·bypassPermissions·dontAsk 모드 · 설정 파일에 저장되는 모드 · 명령줄 인자처럼 적용되는 항목 · 위험 등급 C 요청은
        "모두"에서 폰에 보입니다. 이 세션 동안만이 아닌 것은 폰이 원문 전체를 보인 뒤 3초가 지나야 확인을 누를 수 있고, 넓은 항목마다 무엇이 묻지 않고 실행되는지 경고 한 줄이 붙습니다.
      </p>
      {able.length === 0 && <p className="set-note small">허용 확인에 답할 수 있는 폰이 없습니다(위 "폰에서도 허용 확인 받기" · 기기 관리 권한).</p>}
      {able.map((p) => (
        <label key={p.pid} className="select-row">
          <span>{p.name}</span>
          <select value={p.scope} onChange={(e) => onSet(p.pid, Number(e.target.value))}>
            <option value={0}>끔</option>
            <option value={1}>이 세션 동안만</option>
            <option value={2}>설정에 저장·모드 바꾸기까지</option>
            <option value={3}>모두 — 넓은 규칙·모드 전환·cliArg·위험 등급 C 까지(기본)</option>
          </select>
        </label>
      ))}
      {err && (
        <p className="pf-err" role="alert">
          {err}
        </p>
      )}
    </div>
  );
}

/** 폰 권한 범주의 오류를 어느 카드에 보일지 */
type PermAt = "reply" | "prompts" | "always" | "delegate" | "remote";

/** 폰 권한 범주가 함께 쓰는 값 — 중계 스위치 · 이미지/작업 위임의 폰 허용 · 폰별 "항상 허용" 범위 */
export interface PhonePerm {
  relay: RelayStatus | null;
  /** 중계 상태를 읽지 못한 까닭(읽기 전·읽은 뒤는 null) */
  loadErr: string | null;
  /** 이미지 위임 › 폰에서도 허용·거부(설정 `image_phone`) — 읽기 전 null */
  image: boolean | null;
  /** 작업 위임 › 폰에서도 허용·거부(설정 `delegate_phone`) — 읽기 전 null */
  delegate: boolean | null;
  phones: PromptAlwaysPhone[] | null;
  busy: boolean;
  err: { at: PermAt; msg: string } | null;
}

export interface PhonePermActions {
  flag: (key: RelayKey, on: boolean, at: PermAt) => void;
  relaySet: (key: RelayKey, value: string, at: PermAt) => void;
  setImage: (on: boolean) => void;
  setDelegate: (on: boolean) => void;
  setScope: (pid: string, scope: number) => void;
}

/**
 * 폰 권한 범주의 값 — 설정 창을 열 때 한 번 읽고, 이 범주를 보는 동안은 다시 읽은 뒤 2초마다 중계 상태를 읽는다(폰 연결 절과 같은 주기 — 기기 권한을 그쪽에서 바꿔도 따라온다).
 * 바꾸는 호출은 옮기기 전 그 자리(폰 연결 절 · 허용 확인 카드 · 이미지/작업 위임 카드)와 같다 — 설정 키·IPC·알림 문구 그대로.
 */
function usePhonePerm(visible: boolean, toast: (m: string) => void): [PhonePerm, PhonePermActions] {
  const [relay, setRelay] = useState<RelayStatus | null>(null);
  const [loadErr, setLoadErr] = useState<string | null>(null);
  const [image, setImage] = useState<boolean | null>(null);
  const [delegate, setDelegate] = useState<boolean | null>(null);
  const [phones, setPhones] = useState<PromptAlwaysPhone[] | null>(null);
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<PhonePerm["err"]>(null);
  const loadRelay = useCallback(() => {
    api
      .relayStatus()
      .then((s) => {
        setRelay(s);
        setLoadErr(null);
      })
      .catch((e) => setLoadErr(String(e)));
  }, []);
  const loadImage = useCallback(() => {
    api
      .imageSettings()
      .then((s) => setImage(!!s.phone))
      .catch(() => setImage(null));
  }, []);
  const loadDelegate = useCallback(() => {
    api
      .delegateSettings()
      .then((s) => setDelegate(!!s.phone))
      .catch(() => setDelegate(null));
  }, []);
  const loadPhones = useCallback(() => {
    api
      .promptAlwaysPhones()
      .then(setPhones)
      .catch((e) => setErr({ at: "always", msg: String(e) }));
  }, []);
  useEffect(() => {
    loadRelay();
    loadImage();
    loadDelegate();
    loadPhones();
    if (!visible) return;
    const t = window.setInterval(loadRelay, 2000);
    return () => window.clearInterval(t);
  }, [visible, loadRelay, loadImage, loadDelegate, loadPhones]);

  const relaySet = async (key: RelayKey, value: string, at: PermAt) => {
    setErr(null);
    try {
      await api.relaySet(key, value);
      loadRelay();
    } catch (e) {
      setErr({ at, msg: String(e) });
    }
  };
  const setImagePhone = async (on: boolean) => {
    setBusy(true);
    try {
      await api.setSetting("image_phone", on ? 1 : 0);
      setImage(on);
      toast(on ? "폰에서도 이미지 요청을 허용·거부할 수 있습니다(기기 관리 권한이 있는 기기만)" : "이미지 요청은 이 PC 에서만 허용·거부합니다");
    } catch (e) {
      toast(String(e));
      loadImage();
    } finally {
      setBusy(false);
    }
  };
  const setDelegatePhone = async (on: boolean) => {
    setBusy(true);
    try {
      await api.setSetting("delegate_phone", on ? 1 : 0);
      setDelegate(on);
      toast(on ? "폰에서도 작업 위임을 허용·거부할 수 있습니다(기기 관리 권한이 있는 기기만 · 쓰기 범위는 거부만)" : "작업 위임은 이 PC 에서만 허용·거부합니다");
    } catch (e) {
      toast(String(e));
      loadDelegate();
    } finally {
      setBusy(false);
    }
  };
  const setScope = async (pid: string, scope: number) => {
    setErr(null);
    try {
      await api.promptAlwaysPhoneSet(pid, scope);
    } catch (e) {
      setErr({ at: "always", msg: String(e) });
    }
    loadPhones();
  };
  return [
    { relay, loadErr, image, delegate, phones, busy, err },
    {
      flag: (key, on, at) => void relaySet(key, on ? "1" : "0", at),
      relaySet: (key, value, at) => void relaySet(key, value, at),
      setImage: (on) => void setImagePhone(on),
      setDelegate: (on) => void setDelegatePhone(on),
      setScope: (pid, scope) => void setScope(pid, scope),
    },
  ];
}

/** 폰 권한 범주 머리 — 무엇에 걸리는 스위치인지 · 지금 상태 요약(있는 값만으로) */
export function PhonePermHead({ d, alwaysOn, go }: { d: PhonePerm; alwaysOn: boolean; go?: (id: string) => void }) {
  const r = d.relay;
  const all = d.phones?.filter((p) => p.eligible && p.scope === 3).length;
  return (
    <>
      <p>
        이 범주의 스위치는 연결된 모든 폰에 함께 걸립니다. 기기마다의 단계와 기기 관리 권한은{" "}
        {go ? (
          <GoLink to="phone-devices" go={go}>
            폰 연결 › 연결된 기기
          </GoLink>
        ) : (
          "폰 연결 › 연결된 기기"
        )}
        에서 정합니다.
      </p>
      <p className="set-perm-sum" role="status">
        {!r
          ? d.loadErr
            ? `폰 연결 정보를 읽지 못했습니다: ${d.loadErr}`
            : "상태를 읽는 중"
          : [
              `폰 연결 ${r.enabled ? "켜짐" : "꺼짐"}`,
              `연결된 기기 ${r.devices.length}대`,
              `기기 관리 권한 ${r.devices.filter((x) => x.can_approve).length}대`,
              `폰 답 받기 ${r.paused ? "모두 멈춤" : "받는 중"}`,
              alwaysOn ? `"항상 허용" 범위 "모두" ${all ?? 0}대` : `"항상 허용" 선택지 꺼짐`,
            ].join(" · ")}
      </p>
    </>
  );
}

const relayWait = (d: PhonePerm) => <p className="set-note small">{d.loadErr ? `폰 연결 정보를 읽지 못했습니다: ${d.loadErr}` : "상태를 읽는 중"}</p>;
const permErr = (d: PhonePerm, at: PermAt) => (d.err?.at === at ? <p className="set-err">{d.err.msg}</p> : null);

/** 폰 권한 › 폰 답 받기 — 옮기기 전 폰 연결 절의 세 스위치 그대로 */
export function PermReplyCard({ d, a }: { d: PhonePerm; a: PhonePermActions }) {
  const r = d.relay;
  return (
    <section className="set">
      <h3>폰 답 받기</h3>
      {r ? (
        <>
          <label className="check" data-set-id="phone-paused">
            <input type="checkbox" checked={r.paused} onChange={(e) => a.flag("paused", e.target.checked, "reply")} />
            폰 답 받기 모두 멈춤
          </label>
          <label className="check" data-set-id="phone-confirm">
            <input type="checkbox" checked={r.confirm} onChange={(e) => a.flag("confirm", e.target.checked, "reply")} />
            폰 답을 데스크톱에서 확인한 뒤 전달
          </label>
          <label className="check" data-set-id="phone-bg-resume">
            <input type="checkbox" checked={r.bg_resume} onChange={(e) => a.flag("bg_resume", e.target.checked, "reply")} />
            꺼진 세션은 백그라운드로 이어서 실행 (Claude Code 는 claude --bg --resume · 권한은 기본 설정, Codex 는 codex exec resume · 세션의 샌드박스, 전권이면 낮춤)
          </label>
        </>
      ) : (
        relayWait(d)
      )}
      {permErr(d, "reply")}
    </section>
  );
}

/** 폰 권한 › 위임 — 이미지 위임 · 작업 위임 카드에 있던 "폰에서도 허용·거부" 두 스위치 */
export function PermDelegateCard({ d, a }: { d: PhonePerm; a: PhonePermActions }) {
  return (
    <section className="set">
      <h3>위임 허용·거부(폰)</h3>
      <label className="check" data-set-id="image-phone">
        <input type="checkbox" checked={!!d.image} disabled={d.image === null || d.busy} onChange={(e) => a.setImage(e.target.checked)} />
        이미지 위임 — 폰에서도 허용·거부 받기
      </label>
      <p className="set-note small">
        코노티 앱에서 <strong>기기 관리 권한</strong>을 준 기기(설정 › 폰 연결의 기기 권한)만 요청 글 전문·크기·과금 줄을 보고 허용·거부할 수 있습니다. 새 요청이 오면 그 기기에
        내용 없는 알림("PC 에서 실행 허용을 기다려요")이 갑니다. PC 와 폰 중 먼저 답한 쪽만 적용되고, 폰에서 답하면 이 PC 에 알림이 뜹니다.
        "폰 답 받기 멈춤" 중이거나 그 세션의 폰 답을 막아 두었으면 폰에서는 거부만 할 수 있습니다.
      </p>
      <label className="check" data-set-id="delegate-phone">
        <input type="checkbox" checked={!!d.delegate} disabled={d.delegate === null || d.busy} onChange={(e) => a.setDelegate(e.target.checked)} />
        작업 위임 — 폰에서도 허용·거부 받기 (쓰기 범위는 폰에서 거부만)
      </label>
    </section>
  );
}

/** 폰 권한 › 원격 접속 — 옮기기 전 폰 연결 절의 "원격 접속" 그대로(QR 기기 PC 확인은 허용 확인·명령으로) */
export function PermRemoteCard({ d, a }: { d: PhonePerm; a: PhonePermActions }) {
  const r = d.relay;
  return (
    <section className="set">
      <h3>원격 접속</h3>
      {r ? (
        <>
          <label className="check" data-set-id="phone-remote-account" title="끄면 코노티 계정으로 들어온 기기는 전부 접속을 거절합니다. QR 로 연결한 기기는 그대로입니다.">
            <input type="checkbox" checked={r.remote.account} onChange={(e) => a.flag("account", e.target.checked, "remote")} />
            계정 기기 접속 허용 (끄면 계정 기기만 모두 끊김 · QR 연결 기기는 그대로)
          </label>
          <label
            className="check"
            data-set-id="phone-remote-link"
            title="기기 관리 권한을 준 기기가 다른 기기의 QR 을 찍어 이 PC 에 들이는 것(들어온 기기는 보기만). QR·코드로 이 PC 앞에서 연결하는 것과는 무관합니다."
          >
            <input type="checkbox" checked={r.remote.link} onChange={(e) => a.flag("link", e.target.checked, "remote")} />
            원격으로 새 기기 들이기 허용
          </label>
          {/* 빌드에 직접 연결 기능이 없으면 아예 그리지 않는다(설계 §7-8 — 켤 수 있는 길을 화면에 두지 않는다) */}
          {r.remote.p2p_build && <P2pSwitch remote={r.remote} onSet={(v) => a.flag("p2p", v, "remote")} />}
          <label className="check inline" data-set-id="phone-remote-notify">
            원격 활동 알림
            <select value={r.remote.notify ?? ""} onChange={(e) => a.relaySet("notify", e.target.value, "remote")}>
              <option value="">기본 (계정 기기가 답 이상이면)</option>
              <option value="1">늘 알림</option>
              <option value="0">알리지 않음</option>
            </select>
          </label>
        </>
      ) : (
        relayWait(d)
      )}
      {permErr(d, "remote")}
    </section>
  );
}

/** IDE 확장 — VS Code 계열 IDE 통합 터미널에서 도는 세션에도 세션 설정을 바로 넣게(Rust `session_ide`). 설치는 사용자가 누를 때만 */
function IdeExtBox({ toast }: { toast: (m: string) => void }) {
  const [rows, setRows] = useState<IdeExtRow[] | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const load = useCallback(() => {
    api
      .ideExtList()
      .then(setRows)
      .catch((e) => setErr(String(e)));
  }, []);
  useEffect(load, [load]);
  const install = async (r: IdeExtRow) => {
    setErr(null);
    setBusy(r.id);
    try {
      toast(await api.ideExtInstall(r.id));
    } catch (e) {
      setErr(String(e));
    } finally {
      setBusy(null);
      load();
    }
  };
  return (
    <div className="set-sub" data-set-id="prompts-ide-ext">
      <p className="set-note small">
        <strong>IDE 확장</strong> — Cursor · VS Code · Windsurf · VSCodium 의 통합 터미널에서 도는 Claude Code 세션에도 위 "바로 넣기"를 쓰려면 그 IDE 에 보조 확장
        "Conoti AI — 터미널 세션 연결"을 넣습니다(이 앱이 가진 확장 파일을 그 IDE 의 명령줄 도구로 설치 — 마켓플레이스·네트워크를 거치지 않음). 확장은 이 PC 안에서만
        앱과 이야기하고(앱 데이터 폴더의 본인 전용 소켓 · 요청마다 토큰), 터미널 화면을 읽어 앱에 넘기고 앱이 정한 /model · /effort · Shift+Tab 만 그 터미널에 넣습니다.
        확장이 켜진 뒤 그 터미널에서 시작한 세션부터 됩니다(이미 도는 세션은 Claude Code 를 다시 시작하면) · 셸 통합이 꺼진 터미널은 안 됩니다. JetBrains · iTerm2 ·
        Terminal.app 은 아직입니다(tmux 안에서 실행하면 바로 넣습니다).
      </p>
      {rows && rows.length === 0 && <p className="set-note small">이 PC 에서 VS Code 계열 IDE(명령줄 도구 code · cursor · windsurf · codium)를 찾지 못했습니다.</p>}
      {rows?.map((r) => (
        <div key={r.id} className="select-row">
          <span>
            {r.name} — {r.installed ? `확장 ${r.installed} 설치됨` : "확장 없음"}
            {r.connected > 0 ? ` · 연결된 창 ${r.connected}개` : r.installed ? " · 연결된 창 없음(IDE 를 열면 연결)" : ""}
          </span>
          <button className="btn small" disabled={busy !== null || !r.cli} title={r.cli ? undefined : `${r.name} 명령줄 도구를 찾지 못했습니다`} onClick={() => void install(r)}>
            {busy === r.id ? "설치하는 중…" : !r.installed ? "확장 설치" : r.installed !== r.bundled ? `새 판(${r.bundled})으로 다시 설치` : "다시 설치"}
          </button>
        </div>
      ))}
      {err && (
        <p className="pf-err" role="alert">
          {err}
        </p>
      )}
    </div>
  );
}

export function Settings({ onClose, onHooksChanged, onTags, toast, initialCat, initialJump }: Props) {
  const [hooks, setHooks] = useState<HookStatus | null>(null);
  const [info, setInfo] = useState<AppInfo | null>(null);
  const about = useAbout();
  const offline = useOffline();
  const [autostart, setAutostart] = useState<boolean | null>(null);
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<string | null>(null);

  const [cat, setCat] = useState<SettingsCat>(() => initialCat ?? loadCat());
  const [query, setQuery] = useState("");
  const [active, setActive] = useState(0);
  const [jump, setJump] = useState<{ id: string; block: string; n: number; settle?: boolean } | null>(null);
  const searchRef = useRef<HTMLInputElement>(null);
  const paneRef = useRef<HTMLDivElement>(null);
  const tabRefs = useRef<Partial<Record<SettingsCat, HTMLButtonElement | null>>>({});
  // 검색어를 입력기(한글 등)가 아직 붙들고 있을 때 결과를 누르면 macOS WebKit 은 mousedown 을 입력기에 먼저 넘겼다가 늦게 보낸다 —
  // 페이지에는 mouseup 이 먼저, mousedown 이 나중에 와서 click 이 생기지 않는다(그래서 두 번 눌러야 이동했다 · 실측 순서).
  // 같은 결과 줄에서 mousedown 없이 mouseup 이 오고 곧바로 mousedown 이 오면 그것을 클릭으로 본다. Enter 는 이 문제가 없다.
  const press = useRef<{ down: number | null; up: { i: number; at: number } | null }>({ down: null, up: null });

  // 빌드에 없는 기능(직접 연결)의 항목은 검색에도 나오지 않는다
  const [p2pBuild, setP2pBuild] = useState(false);
  useEffect(() => {
    api
      .relayStatus()
      .then((s) => setP2pBuild(!!s.remote?.p2p_build))
      .catch(quiet("직접 연결 빌드 여부"));
  }, []);
  const entries = useMemo(() => ENTRIES.filter((e) => !e.requires || (e.requires === "p2p" && p2pBuild)), [p2pBuild]);
  const groups = useMemo(() => searchSettings(entries, query, CAT_ORDER, CAT_LABELS), [query, entries]);
  const hits = useMemo(() => flatHits(groups), [groups]);
  const searching = query.trim().length > 0;

  const refresh = () => {
    api.hookStatus().then(setHooks).catch((e) => setErr(String(e)));
    api.appInfo().then(setInfo);
    isEnabled().then(setAutostart).catch(() => setAutostart(null));
  };
  useEffect(refresh, []);

  useEffect(() => {
    try {
      localStorage.setItem(CAT_KEY, cat);
    } catch {
      /* 기억 못 해도 동작에는 지장 없음 */
    }
  }, [cat]);

  useEffect(() => setActive(0), [query]);

  // Esc: 검색 중이면 검색만 지우고, 아니면 닫는다 · ⌘F/Ctrl+F: 이 창이 열려 있는 동안은 설정 검색(목록 검색으로 안 감)
  const queryRef = useRef(query);
  queryRef.current = query;
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        if (queryRef.current) {
          setQuery("");
          searchRef.current?.focus();
        } else onClose();
      }
    };
    const onFind = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && !e.shiftKey && !e.altKey && e.key.toLowerCase() === "f") {
        e.preventDefault();
        e.stopPropagation();
        searchRef.current?.focus();
        searchRef.current?.select();
      }
    };
    window.addEventListener("keydown", onKey);
    window.addEventListener("keydown", onFind, true);
    return () => {
      window.removeEventListener("keydown", onKey);
      window.removeEventListener("keydown", onFind, true);
    };
  }, [onClose]);

  // 검색 결과로 이동 — 범주를 바꾼 뒤 그 항목까지 스크롤하고 잠깐 강조
  useEffect(() => {
    if (!jump) return;
    const pane = paneRef.current;
    const el =
      pane?.querySelector<HTMLElement>(`[data-set-id="${jump.id}"]`) ?? pane?.querySelector<HTMLElement>(`[data-set-id="${jump.block}"]`);
    if (!el || !pane) return;
    // 처음 열며 가는 자리(팔레트에서 고름)는 위쪽 칸이 다 자란 뒤 바로 — smooth 한 번으로는 늦게 자란 칸에 밀렸다(settleScroll.ts)
    const stopSettle = jump.settle ? settleScrollTo(pane, el) : null;
    if (!jump.settle) el.scrollIntoView({ block: "start", behavior: "smooth" });
    el.classList.remove("set-flash");
    void el.offsetWidth; // 같은 항목을 다시 골라도 강조가 다시 돌게
    el.classList.add("set-flash");
    if (!el.hasAttribute("tabindex")) el.setAttribute("tabindex", "-1");
    el.focus({ preventScroll: true });
    const t = window.setTimeout(() => el.classList.remove("set-flash"), 1800);
    return () => {
      window.clearTimeout(t);
      stopSettle?.();
    };
  }, [jump]);

  const goTo = useCallback((e: SettingsEntry, settle = false) => {
    setQuery("");
    setCat(e.cat);
    setJump((j) => ({ id: e.id, block: e.block, n: (j?.n ?? 0) + 1, settle }));
  }, []);

  /** 설정 안의 다른 항목으로(기능 카드의 "폰 권한에서 바꾸기" 등) */
  const jumpTo = useCallback(
    (id: string) => {
      const e = SETTINGS_ENTRIES.find((x) => x.id === id);
      if (e) goTo(e);
    },
    [goTo],
  );
  // 폰 권한 범주의 값 — 그 범주를 보는 동안만 중계 상태를 자주 읽는다
  const [perm, permAct] = usePhonePerm(cat === "phoneperm" && !searching, toast);

  useEffect(() => {
    const e = initialJump ? SETTINGS_ENTRIES.find((x) => x.id === initialJump) : undefined;
    if (e) goTo(e, true);
    // 처음 열 때 한 번만
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const pickCat = (c: SettingsCat) => {
    setQuery("");
    setCat(c);
    paneRef.current?.scrollTo({ top: 0 });
  };

  const onTabKey = (e: ReactKeyboardEvent<HTMLButtonElement>) => {
    const i = CAT_ORDER.indexOf(cat);
    let next = -1;
    if (e.key === "ArrowDown" || e.key === "ArrowRight") next = (i + 1) % CAT_ORDER.length;
    else if (e.key === "ArrowUp" || e.key === "ArrowLeft") next = (i - 1 + CAT_ORDER.length) % CAT_ORDER.length;
    else if (e.key === "Home") next = 0;
    else if (e.key === "End") next = CAT_ORDER.length - 1;
    if (next < 0) return;
    e.preventDefault();
    const c = CAT_ORDER[next];
    pickCat(c);
    tabRefs.current[c]?.focus();
  };

  const onSearchKey = (e: ReactKeyboardEvent<HTMLInputElement>) => {
    if (!searching) return;
    if (e.key === "ArrowDown") {
      e.preventDefault();
      setActive((a) => Math.min(a + 1, Math.max(hits.length - 1, 0)));
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      setActive((a) => Math.max(a - 1, 0));
    } else if (e.key === "Enter") {
      e.preventDefault();
      const h = hits[active];
      if (h) goTo(h.entry);
    }
  };
  // 한글 조합을 확정하는 Enter 는 결과로 가지 않는다(useImeEnter · 팔레트와 같은 판정) — 검색 중이 아닐 때도 키는 판정기가 먼저 본다
  const searchKeys = useImeEnter<HTMLInputElement>(onSearchKey);

  // 검색 결과에서 고른 줄이 보이게
  useEffect(() => {
    if (!searching) return;
    document.getElementById(`set-hit-${active}`)?.scrollIntoView({ block: "nearest" });
  }, [active, searching]);

  const runHooks = async (install: boolean) => {
    setBusy(true);
    setErr(null);
    try {
      const s = install ? await api.installHooks() : await api.uninstallHooks();
      setHooks(s);
      onHooksChanged(s);
      toast(install ? "훅을 설치했습니다" : "훅을 제거했습니다");
    } catch (e) {
      setErr(String(e));
    } finally {
      setBusy(false);
    }
  };

  const setNum = async (key: string, v: number) => {
    await api.setSetting(key, v);
    api.appInfo().then(setInfo);
  };

  const allOn =
    hooks && hooks.missing_events.length === 0 && hooks.wake_missing.length === 0 && !hooks.read_missing && !hooks.stale_command && !hooks.permit_missing;

  /** 블록 → 화면. `Record<BlockId, …>` 라서 settingsIndex 에 블록을 추가하면 여기서 빠진 것을 타입 검사가 잡는다 */
  const BLOCK_VIEW: Record<BlockId, () => ReactNode> = {
    notify: () => (
      <section className="set">
        <h3>알림</h3>
        <label className="check">
          <input type="checkbox" checked={!!info?.notify} onChange={(e) => setNum("notify", e.target.checked ? 1 : 0)} />
          요청이 끝나거나 답을 기다리면 알림 (앱을 보고 있을 때는 띄우지 않음)
        </label>
        <label className="check" data-set-id="notify-body">
          <input
            type="checkbox"
            disabled={!info?.notify}
            checked={!!info?.notify_body}
            onChange={(e) => setNum("notify_body", e.target.checked ? 1 : 0)}
          />
          알림에 응답 첫 줄 보이기 (끄면 제목만 — 잠금 화면에 내용이 안 보임)
        </label>
        <label className="select-row" data-set-id="notify-min">
          <span>이보다 짧게 끝난 요청은 알리지 않기</span>
          <select value={info?.notify_min_sec ?? 0} onChange={(e) => setNum("notify_min_sec", Number(e.target.value))}>
            {NOTIFY_MIN.map((s) => (
              <option key={s} value={s}>
                {s === 0 ? "모두 알림" : s < 60 ? `${s}초` : `${s / 60}분`}
              </option>
            ))}
          </select>
        </label>
        <label className="check">
          <input type="checkbox" disabled={!info?.notify} checked={info?.notice_jump ?? true} onChange={(e) => setNum("notice_jump", e.target.checked ? 1 : 0)} />
          알림 뒤 30초 안에 앱으로 돌아오면 그 세션 열기 (쓰던 초안이 있거나 방금 세션을 골랐으면 목록에서 표시만)
        </label>
      </section>
    ),
    autostart: () => (
      <section className="set">
        <h3>자동 실행</h3>
        <label className="check">
          <input
            type="checkbox"
            disabled={autostart === null}
            checked={!!autostart}
            onChange={async (e) => {
              if (e.target.checked) await enable();
              else await disable();
              setAutostart(await isEnabled());
            }}
          />
          로그인하면 자동으로 실행
        </label>
      </section>
    ),
    theme: () => <ThemeSection />,
    "terminal-app": () => <TerminalAppSection />,
    update: () => <UpdateSection toast={toast} />,
    hooks: () => (
      <section className="set">
        <h3>Claude Code 훅</h3>
        {/* 권한 고지(settings.json 에 읽기 허용 규칙을 넣는다) — 접지 않는다(Note.tsx 원칙: 접힌 채 설치하게 두지 않는다) */}
        <p className="set-note">
          요청·응답은 대화 기록 파일에서 읽습니다. 훅을 설치하면 작업 완료·권한 대기·세션 종료를 즉시 받아 상태가 더 빨리
          정확해지고, <strong>실행 중인 세션에 입력창·폰에서 말을 넣을 수 있습니다</strong>(세션마다 대기 훅 하나가 쉬는 때를 기다림).
          보낸 이미지를 세션이 권한 창 없이 열 수 있게 <strong>첨부 이미지 폴더 읽기 허용</strong> 규칙 하나도 함께 넣습니다(읽기만, 그
          폴더만). 다른 훅·권한은 건드리지 않고, 설치 전에 <code>settings.json.ai-inbox-backup</code> 을 남깁니다.
        </p>
        <p className="set-note" data-set-id="hooks-skill-note">
          설치하면 그 PC 에 있는 도구에 <strong>세션 스킬</strong>(<code>~/.claude/skills/conoti-sessions</code> · <code>~/.codex/skills/conoti-sessions</code>)도 함께 넣고, Codex 에는
          그 스킬의 명령 하나만 묻지 않고 실행하게 하는 <strong>허용 규칙</strong>(<code>~/.codex/rules/conoti-ai.rules</code>)을 둡니다 — 세션 안에서 "세션 목록·정리·전환"을 말로 하려고요.
          제거하면 함께 지웁니다. 같은 이름의 다른 파일은 건드리지 않습니다.
        </p>
        <p className="set-note" data-set-id="hooks-permit-note">
          <strong>{PERMIT_NOTE}.</strong> 설치하면 Claude Code 의 확인 창(도구 허용 · 질문 도구)을 앱의 카드로 받는 훅(<code>PermissionRequest</code>)도 함께 걸립니다 —
          자동으로 허용하는 일은 없고, "항상 허용"·권한 모드 바꾸기는 사람이 카드에서 Claude Code 의 제안을 고를 때만 됩니다. 제거하면 함께 빠집니다. 자세한 것은 "허용 확인" 범주의 "허용 확인·질문을 앱에서 답하기".
        </p>
        {hooks && (
          <>
            <dl className="kv" data-set-id="hooks-status">
              <dt>상태</dt>
              <dd className={allOn ? "ok" : "warn"}>
                {allOn
                  ? "설치됨"
                  : hooks.installed_events.length === 0
                    ? "설치 안 됨"
                    : hooks.stale_command
                      ? "다른 위치의 앱을 가리킴 — 다시 설치하세요"
                      : hooks.missing_events.length
                        ? `일부만 설치됨 (${hooks.missing_events.join(", ")} 없음)`
                        : hooks.wake_missing.length || hooks.read_missing
                          ? "업데이트 필요 — 다시 설치하면 실행 중인 세션에 말을 넣을 수 있습니다"
                          : "다시 설치하면 허용 확인 창을 앱에서 볼 수 있게 됩니다"}
              </dd>
              <dt>이벤트</dt>
              <dd>{[...hooks.installed_events, ...hooks.missing_events].map((e) => (hooks.installed_events.includes(e) ? e : `${e}(없음)`)).join(" · ")}</dd>
              <dt>명령어</dt>
              <dd>
                <code>{hooks.command}</code>
              </dd>
              <dt>설정 파일</dt>
              <dd>
                <code>{hooks.settings_path}</code>
              </dd>
              <dt>허용 확인</dt>
              <dd>
                {hooks.installed_events.length === 0
                  ? "—"
                  : hooks.permit_missing
                    ? "앱에서 받지 않음 — 다시 설치하면 받습니다"
                    : hooks.permit_outdated
                      ? "옛 꼴 — 다시 설치하면 긴 대기가 끊기지 않습니다"
                      : "앱에서 받음(답이 없으면 기존 확인 창)"}
              </dd>
              <dt>이미지 읽기</dt>
              <dd>{hooks.installed_events.length === 0 ? "—" : hooks.read_missing ? "허용 규칙 없음 — 다시 설치하세요" : "허용됨(첨부 이미지 폴더만)"}</dd>
              <dt>마지막 수신</dt>
              <dd>{info?.hook_last_at ? fullTime(info.hook_last_at) : "아직 없음"}</dd>
            </dl>
            <div className="set-row" data-set-id="hooks-install">
              <button className="btn primary" disabled={busy} onClick={() => runHooks(true)}>
                {hooks.installed_events.length ? "다시 설치" : "훅 설치"}
              </button>
              <button className="btn" disabled={busy || hooks.installed_events.length === 0} onClick={() => runHooks(false)}>
                제거
              </button>
            </div>
            <p className="set-note small">
              이미 열려 있는 Claude Code 세션도 다시 시작할 필요 없습니다 — 설치 뒤 몇 초 안에 설정을 다시 읽고 연결됩니다.
            </p>
          </>
        )}
        {err && <p className="set-err">{err}</p>}
        <label className="select-row" data-set-id="hooks-oneshot">
          <span>1회성 요청(claude -p) 처리</span>
          <select
            value={oneShotValue(info?.oneshot_claude)}
            disabled={!info}
            onChange={async (e) => {
              const v = Number(e.target.value);
              await setNum(ONESHOT_CLAUDE_KEY, v);
              toast(oneShotToast(v));
            }}
          >
            {ONESHOT_CHOICES.map((c) => (
              <option key={c.value} value={c.value}>
                {c.label}
              </option>
            ))}
          </select>
        </label>
        <p className="set-note small">
          다른 도구·스크립트가 claude -p 로 한 번 묻고 끝내는 실행입니다. 알림만이면 세션 목록에 만들지 않고 끝났을 때 PC 알림만 띄웁니다(일반의 알림
          설정을 따름 · 폰엔 가지 않음). 터미널·백그라운드(--bg)·IDE·데스크톱 앱 세션, 이 앱의 새 작업 창·폰에서 시작한 실행, 앱의 대화 비우기로
          이어진 세션, 요청이 두 개 이상 이어진 대화, 이미 목록에 있는 세션은 늘 세션입니다. 바꾸면 새로 시작하는 실행부터 따릅니다 — 이미 생긴
          세션은 기록·정리의 세션 정리로 치우세요.
        </p>
      </section>
    ),
    prompts: () => (
      <section className="set">
        <h3>허용 확인·질문을 앱에서 답하기</h3>
        <p className="set-note">
          <strong>{PERMIT_NOTE}.</strong> Claude Code 가 도구 실행 허용을 묻거나 질문 도구로 물으면 그 세션 대화 아래와 세션 목록 맨 위에 카드가 나옵니다.
          허용 확인 카드는 도구 이름과 인자 원문 전체(자르지 않음 · 보이지 않는 글자는 ⟨U+…⟩ 로 드러냄)와 위험 등급(읽기 · 편집·실행 · 위험할 수 있음)을 보이고,
          [허용] · [거부] · [터미널에서 답하기]로 답합니다. 앱은 어떤 경우에도 스스로 허용하지 않습니다. [항상 허용…]은 Claude Code 가 제안한 규칙·폴더·모드를
          원문 그대로 보이고, 고르면 그 제안을 그대로 돌려줍니다 — 같은 규칙에 맞는 다음 호출은 묻지 않고 실행됩니다(아래 "권한 창의 '항상 허용' 선택지 보이기"에서 숨김).
          응답 끝의 선택지·설문은 훅 없이도 카드에서 고르고 써서 답장으로 보낼 수 있습니다. 폰으로는 폰 권한의 "폰에서도 허용 확인 받기"가 켜져 있을 때만 보냅니다(기본 켬 · 끌 수 있음).
        </p>
        <dl className="kv" data-set-id="prompts-status">
          <dt>상태</dt>
          <dd className={hooks && hooks.installed_events.length && !hooks.permit_missing ? "ok" : "warn"}>
            {!hooks ? "확인 중" : hooks.installed_events.length === 0 ? "훅 미설치 — Claude Code·Codex 에서 훅 설치" : hooks.permit_missing ? "다시 설치하면 켜집니다" : "켜짐"}
          </dd>
        </dl>
        <label className="select-row" data-set-id="prompts-agent-first">
          <span>하위 에이전트의 확인 창</span>
          <select value={info?.prompt_agent_terminal ? 1 : 0} onChange={(e) => setNum("prompt_agent_terminal", Number(e.target.value))}>
            <option value={0}>앱·폰에서 먼저 받기(답할 때까지 기다림 · 기본)</option>
            <option value={1}>터미널 창을 먼저 띄우기(짧게 기다림)</option>
          </select>
        </label>
        <p className="set-note small">
          백그라운드로 도는 하위 에이전트는 앱이 답을 기다리는 동안 터미널 확인 창이 뜨지 않고 그 하위 에이전트가 멈춰 있습니다. "앱·폰에서 먼저 받기"면 본 대화와 같이
          아래 "앱이 답을 기다리는 시간"만큼 카드·폰으로 받고(15분 · 1시간 · 그 뒤 3시간마다 다시 알림), 카드의 [터미널에서 답하기]를 누르면 곧바로 터미널 창이 뜹니다.
          "터미널 창을 먼저 띄우기"면 아래 짧은 시간만 기다린 뒤 터미널 창이 뜹니다. 터미널 창이 함께 뜨는 하위 에이전트(백그라운드가 아닌 것)는 어느 쪽이든 길게 기다리고,
          터미널에서 먼저 답하면 카드가 저절로 닫힙니다.
        </p>
        <label className="select-row" data-set-id="prompts-wait">
          <span>터미널 먼저일 때 하위 에이전트의 요청을 기다리는 시간</span>
          <select
            value={info?.prompt_wait_other ?? 30}
            disabled={!info?.prompt_agent_terminal}
            onChange={(e) => setNum("prompt_wait_other", Number(e.target.value))}
          >
            {(info?.prompt_wait_other_choices ?? []).map((v) => (
              <option key={v} value={v}>
                {secLabel(v)}
              </option>
            ))}
          </select>
        </label>
        <p className="set-note small">본 대화의 요청은 권한 모드(manual · auto · acceptEdits · bypass)와 상관없이 터미널 확인 창이 함께 떠 있어 아래 시간만큼 기다립니다.</p>
        <label className="select-row" data-set-id="prompts-wait-manual">
          <span>앱이 답을 기다리는 시간</span>
          <select value={info?.prompt_wait_manual ?? 43200} onChange={(e) => setNum("prompt_wait_manual", Number(e.target.value))}>
            {(info?.prompt_wait_manual_choices ?? []).map((v) => (
              <option key={v} value={v}>
                {secLabel(v)}
              </option>
            ))}
          </select>
        </label>
        <label className="check" data-set-id="prompts-away">
          <input type="checkbox" checked={!!info?.prompt_away} onChange={(e) => setNum("prompt_away", e.target.checked ? 1 : 0)} />
          자리 비움 — "터미널 창을 먼저 띄우기"여도 하위 에이전트의 요청을 최대 30분 기다림(그동안 그 하위 에이전트의 터미널 확인 창이 늦게 뜹니다)
        </label>
        <p className="set-note small">
          앱이 켜져 있는 동안 답을 기다리는 요청은 세션 목록 맨 위에 "대기 N분"으로 보이고, 15분 · 1시간 · 그 뒤 3시간마다 알림으로 다시 알립니다(요청당 6번까지 · 위 알림 설정을 따름 ·
          명령·질문 내용은 알림에 싣지 않음). 본 대화의 manual 모드 요청은 처음 한 번만 알립니다 — 터미널에서 먼저 답한 것을 늘 알아챌 수는 없습니다. 하위 에이전트의 요청은 모드와 상관없이 다시 알립니다.
        </p>
        {/* 폰 쪽 스위치는 폰 권한 한 곳에 — 여기는 상태 한 줄과 이동만 */}
        <p className="set-note small set-perm-line">
          폰에서 받기 — 허용 확인 {onOff(info && !!info.prompt_phone)} · 대화 압축 {onOff(info && !!info.cmd_phone)} · 대화 비우기{" "}
          {onOff(info && !!info.cmd_phone && !!info.cmd_phone_clear)} · 세션 설정 바꾸기 {onOff(info && info.ctl_phone !== false)}
          {" — "}
          <GoLink to="phoneperm-prompts" go={jumpTo}>
            폰 권한에서 바꾸기
          </GoLink>
        </p>
      </section>
    ),
    "prompts-always": () => (
      <section className="set">
        <h3>권한 창의 "항상 허용" 선택지</h3>
        <label className="check" data-set-id="prompts-always">
          <input type="checkbox" checked={info?.prompt_always !== false} onChange={(e) => setNum("prompt_always", e.target.checked ? 1 : 0)} />
          권한 창의 "항상 허용" 선택지 보이기(기본 켬 · 끌 수 있음)
        </label>
        <p className="set-note small">
          Claude Code 가 터미널 확인 창에 "Yes, and don't ask again …"(앞으로 묻지 않기) 줄을 줄 때, 카드에도 그 목록을 <strong>그대로</strong> 보입니다 — 앱은 규칙을 짓지 않고
          Claude Code 가 제안한 규칙·저장 위치·모드 바꾸기만 돌려줍니다. 설정 파일에 저장되거나 모드를 바꾸거나 넓은 규칙이거나 위험할 수 있는 요청(C)이면 경고와 함께 한 번 더 확인합니다.
          인자를 읽을 수 없는 요청 · 숨은 글자가 있는 요청 · 질문 도구에는 보이지 않습니다(사람이 본 것과 적용될 것이 같다고 보장할 수 없음). 터미널의 "Yes, and switch to auto mode" 줄은 제안 목록이 아니라 터미널 화면만의 선택지라 앱·폰에 보이지 않습니다.
        </p>
        <p className="set-note small set-perm-line">
          폰마다 고르는 "항상 허용" 범위는{" "}
          <GoLink to="prompts-always-phone" go={jumpTo}>
            폰 권한 › 허용 확인·명령
          </GoLink>
          에서 정합니다(이 선택지를 켜 두었을 때만 쓰입니다).
        </p>
      </section>
    ),
    "prompts-ctl-live": () => (
      <section className="set">
        <h3>세션 설정 바로 넣기 (tmux · IDE 확장)</h3>
        <label className="check" data-set-id="prompts-ctl-live">
          <input type="checkbox" checked={info?.ctl_live !== false} onChange={(e) => setNum("ctl_live", e.target.checked ? 1 : 0)} />
          세션 설정을 실행 중인 터미널 세션에 바로 넣기(tmux · IDE 확장 · 기본 켬 · 끌 수 있음)
        </label>
        <p className="set-note small">
          PC·폰에서 모드·모델·effort 를 바꾸면, 그 Claude Code 세션이 tmux 안에서 돌고 있을 때 이 앱이 그 입력 칸에 /model · /effort 를 쳐 넣거나 Shift+Tab 으로 모드를
          맞춥니다(쉬는 중일 때 — 일하는 중이면 턴이 끝난 뒤, 최대 10분 기다림). 쓰던 글은 Ctrl+S 로 비켜 두었다가 되돌리고, /model·/effort 가 함께 바꾸는 새 세션 기본값
          (settings.json 의 model · modelSettings)은 넣기 전 값으로 되돌립니다. 대화가 캐시돼 있을 때 Claude Code 가 묻는 "Switch model?" 에는 "예"로 답합니다.
          Cursor·VS Code 등 VS Code 계열 IDE 의 통합 터미널은 아래 IDE 확장을 넣으면 같은 방식으로 바로 넣고, 그 밖에 입력을 넣을 길이 없는 터미널은 바로 넣지 못하고(까닭을
          보여 줌) 다음 이어 실행 때 붙습니다. 끄면 언제나 다음 이어 실행 때만.
        </p>
        <IdeExtBox toast={toast} />
      </section>
    ),
    "prompts-permit-auto": () => (
      <section className="set">
        <h3>허용 확인 훅 자동으로 맞추기</h3>
        <label className="check" data-set-id="prompts-permit-auto">
          <input
            type="checkbox"
            checked={info?.permit_auto_on ?? info?.permit_auto === true}
            onChange={(e) => setNum("permit_auto", e.target.checked ? 1 : 0)}
          />
          허용 확인 훅 자동으로 맞추기(기본 켬 · 끌 수 있음) — 앱이 켜질 때(업데이트 뒤 포함) 허용 확인 훅이 빠졌거나 옛 꼴이면 지금 앱으로 다시 맞춤
        </label>
        <p className="set-note small">
          Claude Code 훅을 설치해 둔 경우에만 동작하고(훅을 설치하지 않았으면 묻지도 더하지도 않습니다), settings.json 의 이 앱 허용 확인 훅 한 줄만 바꿉니다(다른 훅·설정은
          그대로 · 처음 바꾸기 전 사본은 settings.json.ai-inbox-backup). 이미 맞으면 아무것도 쓰지 않습니다. 끄면 위의 [다시 설치]로만 맞춥니다.
        </p>
      </section>
    ),
    "phoneperm-reply": () => <PermReplyCard d={perm} a={permAct} />,
    "phoneperm-prompts": () => (
      <section className="set">
        <h3>허용 확인·명령</h3>
        <label className="check" data-set-id="prompts-phone">
          <input type="checkbox" checked={!!info?.prompt_phone} onChange={(e) => setNum("prompt_phone", e.target.checked ? 1 : 0)} />
          폰에서도 허용 확인 받기(기본 켬 · 끌 수 있음)
        </label>
        <p className="set-note small">
          켜져 있으면 기기 관리 권한이 있는 폰(Conoti 앱)에서만 허용 확인·질문에 답할 수 있습니다(답 보내기만 허락한 기기는 안 됨). 폰은 이 카드와 같은 인자 원문 전체를 보고 답하고, PC 와 폰 중 먼저 답한 쪽만 적용됩니다.
          인자를 읽을 수 없거나 원문이 64 KiB 를 넘는 요청은 폰에서 거부만 할 수 있고, 위험할 수 있는 요청(C)은 폰에서 한 번 더 확인합니다. "폰 답 받기 멈춤"과 세션별 폰 답 막기는
          허용·답만 막습니다(거부는 됩니다). 폰이 답하면 이 PC 에 알림이 뜹니다. 새 요청은 내용 없는 푸시로만 알립니다. Computer Use 앱 허용 · 다른 세션이 보낸 메시지 승인 · 사용량 동의
          같은 창은 허용 확인 훅으로 오지 않아 폰에서도 답할 수 없습니다(이 창은 PC 화면에서 직접 눌러야 합니다).
        </p>
        {info?.prompt_always !== false ? (
          <AlwaysPhones phones={perm.phones} err={perm.err?.at === "always" ? perm.err.msg : null} onSet={permAct.setScope} />
        ) : (
          <p className="set-note small set-perm-line" data-set-id="prompts-always-phone">
            폰별 "항상 허용" 범위 — 허용 확인에서 꺼 둠(권한 창의 "항상 허용" 선택지가 꺼져 있어 쓰이지 않습니다){" "}
            <GoLink to="prompts-always" go={jumpTo}>
              허용 확인에서 켜기
            </GoLink>
          </p>
        )}
        <label className="check" data-set-id="prompts-cmd-phone">
          <input type="checkbox" checked={!!info?.cmd_phone} onChange={(e) => setNum("cmd_phone", e.target.checked ? 1 : 0)} />
          폰에서 대화 압축(/compact) 받기(기본 켬)
        </label>
        <label className="check" data-set-id="prompts-cmd-clear">
          <input type="checkbox" checked={!!info?.cmd_phone_clear} disabled={!info?.cmd_phone} onChange={(e) => setNum("cmd_phone_clear", e.target.checked ? 1 : 0)} />
          폰에서 대화 비우기(/clear)도 받기(기본 켬 · 끌 수 있음 — 대화 맥락이 사라집니다 · 폰에서 3초 뒤 한 번 더 확인)
        </label>
        <p className="set-note small">
          세션 메뉴의 [대화 압축]·[대화 비우기]와 입력창의 / 목록은 이 PC 가 정해진 명령(claude -p --resume … /compact · /clear)을 실행합니다 — 꺼진 세션과 쉬고 있는
          백그라운드 세션만 됩니다(백그라운드 세션은 멈춘 뒤). 터미널에서 실행 중인 세션은 앱이 넣는 말이 명령이 아니라 글로 전달돼 처리되지 않으므로 그 터미널에서 직접
          입력해야 합니다. 폰은 기기 관리 권한이 있는 기기만, 비우기는 위 설정을 켰을 때만 되고, "폰 답 받기 멈춤"·세션별 폰 답 막기를 따릅니다. 폰이 시작하면 이 PC 에
          알림이 뜹니다(같은 세션 2분에 한 번 · 하루 20회). 압축은 구독 사용량을 씁니다.
        </p>
        <label className="check" data-set-id="prompts-ctl-phone">
          <input type="checkbox" checked={info?.ctl_phone !== false} onChange={(e) => setNum("ctl_phone", e.target.checked ? 1 : 0)} />
          폰에서 세션 설정(권한 모드·모델·effort) 바꾸기 받기(기본 켬)
        </label>
        <p className="set-note small">
          세션 메뉴의 [세션 설정]과 같은 일을 폰에서 합니다 — 고른 값은 이 앱이 그 세션을 다음에 이어 실행할 때 붙고, 허용 확인 카드에서는 [허용하고 모드 바꾸기]로
          권한 모드를 바로 바꿉니다. 기기 관리 권한이 있는 기기만, "폰 답 받기 멈춤"·세션별 폰 답 막기를 따릅니다. 전부 허용(bypassPermissions · 전권 샌드박스)도
          고를 수 있고(폰별 "항상 허용" 범위가 "모두"일 때만 — auto·dontAsk 도 같음), 폰이 그렇게 바꾼 세션으로 가는 폰 말은 아래 설정이 켜져 있으면 PC 확인을
          거칩니다(QR 기기 포함). 폰이 바꾸면 이 PC 에 알림이 뜹니다.
        </p>
        <label className="check" data-set-id="prompts-ctl-phone-confirm">
          <input type="checkbox" checked={info?.ctl_phone_confirm !== false} onChange={(e) => setNum("ctl_phone_confirm", e.target.checked ? 1 : 0)} />
          폰이 전부 허용으로 바꾼 세션으로 가는 폰 말은 PC 확인(기본 켬 · 끌 수 있음)
        </label>
        {perm.relay && (
          <label
            className="check"
            data-set-id="phone-qr-confirm"
            title="QR 기기도 전권 세션·권한 모드를 모르는 세션으로 가는 말은 PC 확인을 거칩니다(계정 기기는 늘)."
          >
            <input type="checkbox" checked={perm.relay.remote.qr_perm_confirm} onChange={(e) => permAct.flag("qr_perm_confirm", e.target.checked, "prompts")} />
            QR 기기도 전권 세션으로 가는 말은 PC 에서 확인
          </label>
        )}
        {perm.err?.at === "prompts" && <p className="set-err">{perm.err.msg}</p>}
      </section>
    ),
    "phoneperm-delegate": () => <PermDelegateCard d={perm} a={permAct} />,
    "phone-remote": () => <PermRemoteCard d={perm} a={permAct} />,
    image: () => <ImageSection toast={toast} phone={perm.image} go={jumpTo} />,
    delegate: () => <DelegateSection toast={toast} phone={perm.delegate} go={jumpTo} />,
    skills: () => <SkillsSection toast={toast} />,
    codex: () => <CodexSection toast={toast} />,
    cli: () => <CliPrefsSection toast={toast} />,
    collect: () => (
      <section className="set">
        <h3>수집</h3>
        <label className="select-row" data-set-id="collect-backfill">
          <span>처음 볼 때 가져올 기간</span>
          <select value={info?.backfill_days ?? 7} onChange={(e) => setNum("backfill_days", Number(e.target.value))}>
            {BACKFILL.map((d) => (
              <option key={d} value={d}>
                최근 {d}일
              </option>
            ))}
          </select>
        </label>
        <div className="set-row" data-set-id="collect-rescan">
          <button
            className="btn"
            onClick={async () => {
              await api.rescan();
              toast("처음부터 다시 수집합니다 (읽음·별표는 유지)");
            }}
          >
            처음부터 다시 수집
          </button>
        </div>
        <p className="set-note small">
          기간을 바꾸면 "다시 수집" 때 적용됩니다. 그 전에 끝난 요청은 이미 본 것으로 들어갑니다.
        </p>
      </section>
    ),
    usage: () => <UsageSettings toast={toast} />,
    clear: () => <ClearSection toast={toast} />,
    "session-tidy": () => <SessionTidySettings toast={toast} />,
    tags: () => (
      <section className="set">
        <h3>요청 태그</h3>
        <Note>한 세션에서 여러 주제를 다룰 때 요청마다 주제 태그를 달아 나눠 봅니다. 자동 태깅 규칙은 이 PC 안에서만 돌고, 모델 제안(선택)은 기본 꺼져 있습니다.</Note>
        <div className="set-row">
          <button className="btn" onClick={onTags}>
            태그·자동 규칙 관리…
          </button>
        </div>
      </section>
    ),
    sched: () => <ScheduleSection toast={toast} />,
    history: () => <HistorySection toast={toast} />,
    digest: () => <DigestSection toast={toast} />,
    phone: () => <PhoneSection toast={toast} onGo={jumpTo} />,
    login: () => <LoginSection toast={toast} />,
    account: () => <AccountSection toast={toast} />,
    "about-version": () => (
      <section className="set">
        <h3>버전</h3>
        {info && (
          <dl className="kv">
            <dt>버전</dt>
            <dd>
              {about ? (
                <>
                  <span className="about-line">{`v${about.version} · 빌드 ${localBuild(about.build_time)} · DB 스키마 v${about.schema_version}`}</span>
                  <CopyReport about={about} toast={toast} />
                </>
              ) : (
                `v${info.version}`
              )}
            </dd>
          </dl>
        )}
      </section>
    ),
    "about-data": () => (
      <section className="set">
        <h3>기록 · 데이터 폴더</h3>
        {info && (
          <dl className="kv">
            <dt>기록</dt>
            <dd>
              세션 {info.sessions.toLocaleString()} · 요청 {info.turns.toLocaleString()} · DB{" "}
              {(info.db_bytes / 1024 / 1024).toFixed(1)}MB
            </dd>
            <dt>데이터</dt>
            <dd>
              <button className="link" onClick={() => api.revealDataDir()}>
                {info.data_dir}
              </button>
            </dd>
            <dt>대화 기록</dt>
            <dd>
              <code>{info.projects_dir}</code>
            </dd>
          </dl>
        )}
        {/* 폰 음성 대화 받아쓰기(0.13.0) — 데이터를 지우는 자리에도 같은 단추 */}
        <div data-set-id="about-backups">
          <BackupCopiesRow toast={toast} />
        </div>
        <div data-set-id="about-voice">
          <VoiceDataRow toast={toast} />
        </div>
      </section>
    ),
  };

  const count = hits.length;
  return (
    <div className="modal-back" onClick={onClose}>
      <div className="modal settings" role="dialog" aria-modal="true" aria-labelledby="set-title" onClick={(e) => e.stopPropagation()}>
        <header className="modal-head set-head">
          <h2 id="set-title">설정</h2>
          <div className="search set-search">
            <Search size={15} aria-hidden />
            <input
              ref={searchRef}
              type="text"
              role="combobox"
              aria-label="설정 검색"
              aria-expanded={searching}
              aria-controls="set-results"
              aria-autocomplete="list"
              aria-activedescendant={searching && hits[active] ? `set-hit-${active}` : undefined}
              placeholder={`설정 검색 (${kbd("⌘F")})`}
              spellCheck={false}
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              {...searchKeys}
            />
            {query && (
              <button className="icon-btn" title="검색 지우기 (Esc)" onClick={() => (setQuery(""), searchRef.current?.focus())}>
                <X size={14} />
              </button>
            )}
          </div>
          <button className="icon-btn" onClick={onClose} title="닫기">
            <X size={18} />
          </button>
        </header>
        <OfflineBand offline={offline} />

        <div className="set-body">
          <nav className="set-nav" aria-label="설정 범주">
            <div role="tablist" aria-orientation="vertical" className="set-tabs">
              {SETTINGS_CATS.map((c, i) => {
                const Icon = CAT_ICON[c.id];
                const on = c.id === cat;
                // 묶음 머리(기본 · AI 세션 · 폰·계정 · 기록 · 정보) — 누르는 칸이 아니어서 화면 읽기에서는 건너뛴다(탭 이름·설명은 그대로)
                const groupHead = i === 0 || SETTINGS_CATS[i - 1].group !== c.group;
                return (
                  <Fragment key={c.id}>
                    {groupHead && (
                      <div className="set-tab-group" aria-hidden="true">
                        {c.group}
                      </div>
                    )}
                    <button
                      ref={(el) => {
                        tabRefs.current[c.id] = el;
                      }}
                      id={`set-tab-${c.id}`}
                      role="tab"
                      aria-selected={on && !searching}
                      aria-controls={`set-panel-${c.id}`}
                      tabIndex={on ? 0 : -1}
                      className={`set-tab${on && !searching ? " on" : ""}`}
                      title={c.desc}
                      onClick={() => pickCat(c.id)}
                      onKeyDown={onTabKey}
                    >
                      <Icon size={15} aria-hidden />
                      <span>{c.label}</span>
                    </button>
                  </Fragment>
                );
              })}
            </div>
          </nav>

          <div className="set-pane" ref={paneRef}>
            <p className="sr-only" aria-live="polite">
              {searching ? (count ? `설정 ${count}개 항목이 일치합니다` : "일치하는 설정이 없습니다") : ""}
            </p>
            {searching && (
              <div className="set-results">
                {count === 0 ? (
                  <p className="set-empty">
                    「{query.trim()}」와 일치하는 설정이 없습니다. 다른 낱말로 찾아보세요 — 예: 알림, 훅, 예약, 폰, 버전
                  </p>
                ) : (
                  <>
                    <p className="set-count">{count}개 항목</p>
                    <div id="set-results" role="listbox" aria-label="설정 검색 결과">
                      {groups.map((g) => (
                        <div key={g.cat} role="group" aria-label={CAT_LABELS[g.cat as SettingsCat]} className="set-hit-group">
                          <h4>{CAT_LABELS[g.cat as SettingsCat]}</h4>
                          {g.hits.map((h) => {
                            const i = hits.indexOf(h);
                            return (
                              <div
                                key={h.entry.id}
                                id={`set-hit-${i}`}
                                role="option"
                                aria-selected={i === active}
                                className={`set-hit${i === active ? " on" : ""}`}
                                onMouseEnter={() => setActive(i)}
                                onMouseDown={() => {
                                  const p = press.current;
                                  if (p.up?.i === i && lateDownIsClick(p.up.at, Date.now())) {
                                    press.current = { down: null, up: null };
                                    goTo(h.entry);
                                    return;
                                  }
                                  press.current = { down: i, up: null };
                                }}
                                onMouseUp={() => {
                                  const p = press.current;
                                  press.current = { down: null, up: p.down === i ? null : { i, at: Date.now() } };
                                }}
                                onClick={() => goTo(h.entry)}
                              >
                                <span className="set-hit-title">
                                  <Marked segs={h.title} />
                                </span>
                                <span className="set-hit-desc">
                                  <Marked segs={h.desc} />
                                </span>
                                {h.via.length > 0 && <span className="set-hit-via">관련어: {h.via.join(", ")}</span>}
                              </div>
                            );
                          })}
                        </div>
                      ))}
                    </div>
                  </>
                )}
              </div>
            )}
            {/* 범주 화면은 모두 그려 두고 고른 것만 보인다 — 범주를 오가도 입력·QR 같은 상태가 유지되고, 여는 순간의 불러오기도 예전과 같다 */}
            {SETTINGS_CATS.map((c) => (
              <div
                key={c.id}
                id={`set-panel-${c.id}`}
                role="tabpanel"
                aria-labelledby={`set-tab-${c.id}`}
                className="set-panel"
                hidden={searching || c.id !== cat}
              >
                <header className="set-cat-head">
                  <h3>{c.label}</h3>
                  <p>{c.desc}</p>
                  {c.id === "phoneperm" && <PhonePermHead d={perm} alwaysOn={info?.prompt_always !== false} go={jumpTo} />}
                </header>
                {SETTINGS_BLOCKS.filter((b) => b.cat === c.id).map((b) => (
                  <div key={b.id} className="set-block" data-set-id={b.id}>
                    {BLOCK_VIEW[b.id]()}
                  </div>
                ))}
              </div>
            ))}
          </div>
        </div>
      </div>
    </div>
  );
}

const REPLY_STATE: Record<string, string> = {
  confirm: "데스크톱 확인 대기",
  delivering: "전달 중",
  delivered: "전달됨",
  handled: "처리됨",
  rejected: "보류",
};

function CopyLine({ text, toast }: { text: string; toast: (m: string) => void }) {
  return (
    <div className="copy-line">
      <code>{text}</code>
      <button
        className="icon-btn"
        title="복사"
        onClick={async () => {
          await writeText(text);
          toast("복사했습니다");
        }}
      >
        <Copy size={15} />
      </button>
    </div>
  );
}

const LINK_STATE: Record<string, string> = {
  off: "꺼짐",
  connecting: "중계에 연결하는 중",
  online: "연결됨",
  error: "연결 안 됨",
  upgrade: "업데이트 필요",
};

/** 새 버전 — 알림만 하고, 설치는 사용자가 고를 때 */
function UpdateSection({ toast }: { toast: (m: string) => void }) {
  const [u, setU] = useState<UpdateState | null>(null);
  const [busy, setBusy] = useState(false);
  const load = () => api.updateState().then(setU).catch(() => setU(null));
  useEffect(() => {
    load();
  }, []);
  if (!u) return null;
  return (
    <section className="set">
      <h3>업데이트</h3>
      <dl className="kv">
        <dt>지금 버전</dt>
        <dd>{u.current}</dd>
        <dt>새 버전</dt>
        <dd>
          {u.installed
            ? `${u.installed} 설치됨 — 다시 시작하면 적용`
            : u.available
              ? `${u.available.version} 받을 수 있음 — 목록 아래 알림에서 업데이트`
              : u.last_error
                ? "확인하지 못함"
                : u.last_check
                  ? "최신입니다"
                  : "아직 확인 안 함"}
        </dd>
        {u.last_check && (
          <>
            <dt>마지막 확인</dt>
            <dd>
              {fullTime(u.last_check)}
              {u.last_error ? ` — ${u.last_error}` : ""}
            </dd>
          </>
        )}
      </dl>
      <label className="check" data-set-id="update-check">
        <input
          type="checkbox"
          checked={u.check}
          onChange={async (e) => {
            await api.updateSetCheck(e.target.checked);
            load();
          }}
        />
        새 버전이 나오면 알림 (6시간마다 github.com 의 공개 릴리스 정보만 확인 · 설치는 직접 고를 때만)
      </label>
      <div className="set-row" data-set-id="update-now">
        <button
          className="btn"
          disabled={busy}
          onClick={async () => {
            setBusy(true);
            try {
              const a = await api.updateCheckNow();
              toast(a ? `새 버전 ${a.version} 이 있습니다` : "최신 버전입니다");
            } catch (e) {
              toast(`확인하지 못했습니다 — ${e}`);
            }
            setBusy(false);
            load();
          }}
        >
          지금 확인
        </button>
      </div>
      <p className="set-note small">받은 업데이트는 앱에 고정된 공개키로 서명을 확인한 뒤에만 설치합니다.</p>
    </section>
  );
}

/**
 * 설정 › 폰 연결(그리고 왼쪽 아래 [폰] 창) — 연결 상태·켜기 · 새 기기 연결 · 연결된 기기 · 새 결과 폰 알림 · 음성 대화 기록 · 채널 · 최근 폰 답.
 * 모든 폰에 함께 걸리는 스위치(폰 답 받기 · 원격 접속 · QR 기기 PC 확인)는 설정 › 폰 권한 한 곳에 있다 — 여기에는 상태 한 줄과 이동만.
 * `onGo` 는 설정의 그 항목으로 가는 길(설정 안에서는 범주 이동, [폰] 창에서는 창을 닫고 설정을 연다) · `preset` 은 시험용(불러오지 않고 그 값으로 그린다).
 */
export function PhoneSection({
  toast,
  autoOffer = false,
  onGo,
  preset,
}: {
  toast: (m: string) => void;
  autoOffer?: boolean;
  onGo?: (id: string) => void;
  preset?: RelayStatus;
}) {
  const [st, setSt] = useState<RelayStatus | null>(preset ?? null);
  const [offer, setOffer] = useState<RelayOffer | null>(preset?.offer ?? null);
  const [err, setErr] = useState<string | null>(null);
  const load = () =>
    api
      .relayStatus()
      .then((s) => {
        setSt(s);
        setOffer(s.offer);
      })
      .catch((e) => setErr(String(e)));
  useEffect(() => {
    if (preset) return;
    load();
    const t = window.setInterval(load, 2000);
    return () => window.clearInterval(t);
  }, []);
  // 창을 열자마자 QR 을 보여 준다(아직 연결한 폰이 없을 때) — 오프라인 스위치가 켜져 있거나 아직 모르면 하지 않는다(QR 은 폰 연결을 켠다)
  const [autoDone, setAutoDone] = useState(false);
  const offline = useOffline();
  useEffect(() => {
    if (!shouldAutoOffer({ autoOffer, autoDone, offline, loaded: !!st, hasOffer: !!st?.offer, devices: st?.devices.length ?? 0 })) return;
    setAutoDone(true);
    api
      .relayNewOffer()
      .then((o) => {
        setOffer(o);
        load();
      })
      .catch((e) => setErr(String(e)));
  }, [autoOffer, autoDone, st, offline]);
  if (!st) return err ? <p className="set-err">폰 연결 정보를 읽지 못했습니다: {err}</p> : null;

  const set = async (key: RelayKey, value: string) => {
    setErr(null);
    try {
      await api.relaySet(key, value);
      load();
    } catch (e) {
      setErr(String(e));
    }
  };
  const flag = (key: RelayKey, v: boolean) => set(key, v ? "1" : "0");

  return (
    <section className="set">
      <h3>폰 연결 (코노티 앱)</h3>
      <Note>
        코노티 앱의 홈 → AI 작업에서 이 PC 의 세션·요청·문서를 보고, 답을 보내 작업을 이어갑니다. 내용은 PC 와 폰에서만
        풀리는 종단간 암호문으로 오가고, 코노티 서버는 암호문을 넘겨 줄 뿐 읽거나 저장하지 않습니다. 켤 때만 네트워크를
        씁니다.
      </Note>
      <dl className="kv">
        <dt>상태</dt>
        <dd className={st.status.state === "online" ? "ok" : st.status.state === "error" ? "warn" : ""}>
          {st.enabled ? LINK_STATE[st.status.state] ?? st.status.state : "꺼짐"}
          {st.enabled && st.status.state === "online" && st.status.phones_online > 0 && ` · 폰 ${st.status.phones_online}대 보는 중`}
          {st.enabled && st.status.error && st.status.state !== "online" && ` — ${st.status.error}`}
        </dd>
        <dt>서버</dt>
        <dd>
          {/* 공개 릴리스는 운영 서버 하나 — 고르는 칸은 내부 시험 빌드(__DEV_SERVER__)에만 컴파일된다(Rust 도 운영 빌드는 다른 값을 거절) */}
          {__DEV_SERVER__ ? (
            <select value={st.env} onChange={(e) => set("env", e.target.value)}>
              <option value="prod">코노티 (conoti.app)</option>
              <option value="dev">코노티 개발 서버 (dev.conoti.app)</option>
            </select>
          ) : (
            "코노티 (conoti.app)"
          )}
        </dd>
        <dt>폰 권한</dt>
        <dd className="set-perm-line">
          폰 답 받기 {st.paused ? "모두 멈춤" : "받는 중"}
          {onGo && (
            <>
              {" · "}
              <GoLink to="phoneperm-reply" go={onGo}>
                폰 권한 설정…
              </GoLink>
            </>
          )}
        </dd>
      </dl>
      <label className="check">
        <input type="checkbox" checked={st.enabled} onChange={(e) => flag("enabled", e.target.checked)} />
        폰 연결 켜기
      </label>

      <div data-set-id="phone-pair">
        <PairPanel st={st} offer={offer} setOffer={setOffer} reload={load} toast={toast} />
      </div>
      {onGo && (
        <p className="set-note small set-perm-line">
          계정 기기 접속 · 원격으로 새 기기 들이기 · 원격 활동 알림은{" "}
          <GoLink to="phone-remote" go={onGo}>
            폰 권한 › 원격 접속
          </GoLink>
          , 코노티 계정 — PC 연결(계정으로 이 컴퓨터 연결)은{" "}
          <GoLink to="account" go={onGo}>
            계정
          </GoLink>
          에 있습니다.
        </p>
      )}

      {st.devices.length > 0 && (
        <div data-set-id="phone-devices">
          <h4>연결된 기기</h4>
          <p className="set-note small">
            단계: 보기만 · 답 보내기 · 예약까지 · 기록 관리까지. 권한을 올리는 것은 이 화면에서만 됩니다(먼저 기기 종류를 고르세요). 새로 연결한 기기는
            기본으로 보기만 할 수 있습니다.
          </p>
          <DeviceList devices={st.devices} remote={st.remote} reload={load} toast={toast} />
        </div>
      )}

      <div data-set-id="phone-options">
      <label className="check">
        <input type="checkbox" checked={st.push} onChange={(e) => flag("push", e.target.checked)} />
        새 결과가 나오면 폰에 알림 (알림에는 내용 없이 "새 결과가 도착했어요"만 — 폰 앱이 열려 있으면 보내지 않음)
      </label>
      </div>

      <div data-set-id="phone-voice">
        <h4>음성 대화 기록</h4>
        <p className="set-note small">
          코노티 앱의 음성 대화(음성 AI 와 나눈 말)를 받아쓴 글을 종단간 암호 통로로 받아 <strong>이 PC 의 DB 에만</strong> 저장하고, 그 세션 대화 화면에
          카드로 보여 줍니다. 답 보내기 이상 허용한 기기에서만 받습니다. 지우기 전까지 보관합니다(자동 삭제 없음). DB 는 이 PC 사용자만 읽을 수 있게
          둘 뿐 따로 암호화하지는 않습니다. 끝난 대화는 같은 세션에 다음 요청을 보낼 때 참고로 한 번 함께 가서 그 세션의 AI(Claude Code·Codex)가 읽을 수
          있습니다 — 앱이 따로 모델을 부르지는 않습니다.
        </p>
        <label className="check">
          <input type="checkbox" checked={st.voice} onChange={(e) => flag("voice", e.target.checked)} />
          폰 음성 대화 기록 받기 (끄면 폰에 알리지 않고, 보내도 받지 않음)
        </label>
        <label className="check">
          <input type="checkbox" checked={st.voice_auto} onChange={(e) => flag("voice_auto", e.target.checked)} />
          끝난 음성 대화를 다음 요청에 참고로 붙이기 (입력창·폰 답 — 예약 전송 제외 · 600자 이하는 원문, 길면 파일 경로와 첫 말·끝 말 · 끄면 카드에서 하나씩)
        </label>
        <VoiceClear count={st.voice_notes} toast={toast} onDone={load} />
      </div>

      <div data-set-id="phone-channel">
      <h4>실행 중인 세션에 폰 답 넣기</h4>
      <Note small>
        Claude Code 의 채널 기능(연구 미리보기)을 씁니다. 한 번 등록한 뒤, 세션을 아래 옵션으로 시작하면 폰 답이 그 세션
        대화에 바로 이어집니다. 시작할 때 뜨는 개발 채널 경고에서 1번을 고르세요.
      </Note>
      {st.channel_stale ? (
        <>
          <Note small>
            등록해 둔 채널이 지금은 없는 앱 경로(<code>{st.channel_stale.registered}</code>)를 가리킵니다 — 앱 이름·설치 폴더가 바뀌었습니다.
            아래 명령으로 다시 등록하세요(옛 등록을 지우고 지금 경로로 등록합니다).
          </Note>
          <CopyLine text={st.channel_stale.fix_command} toast={toast} />
        </>
      ) : (
        <CopyLine text={st.mcp_add_command} toast={toast} />
      )}
      <CopyLine text={st.start_command} toast={toast} />
      </div>

      {st.replies.length > 0 && (
        <div data-set-id="phone-replies">
          <h4>최근 폰 답</h4>
          <ul className="replies">
            {st.replies.map((r) => (
              <li key={r.reply_id}>
                <span className="r-time">{fullTime(r.received_at).slice(5, 16)}</span>
                <span className="r-who">{r.session_name ?? "?"}</span>
                <span className="r-text">{r.text}</span>
                <span className={`r-state ${r.state}`}>{REPLY_STATE[r.state] ?? r.state}</span>
                {r.note && <span className="r-note">{r.note}</span>}
              </li>
            ))}
          </ul>
        </div>
      )}
      {err && <p className="set-err">{err}</p>}
    </section>
  );
}

/** [저장된 음성 대화 모두 지우기](0.13.0) — 폰 연결 절과 "기록 · 데이터 폴더" 절이 같이 쓴다. 세션을 지우면 그 세션의 음성 대화도 함께 지워진다 */
function VoiceClear({ count, toast, onDone }: { count: number; toast: (m: string) => void; onDone: () => void }) {
  const [busy, setBusy] = useState(false);
  return (
    <div className="set-row">
      <span>저장된 음성 대화 {count.toLocaleString()}건</span>
      <button
        className="btn danger"
        disabled={busy || count === 0}
        onClick={async () => {
          if (!window.confirm(`저장된 음성 대화 ${count}건을 이 PC 에서 모두 지웁니다(받아쓰기 파일 포함). 이미 요청에 붙여 보낸 글은 그 요청 기록에 남습니다. 지울까요?`)) return;
          setBusy(true);
          try {
            const n = await api.voiceClearAll();
            toast(`음성 대화 ${n}건을 지웠습니다`);
          } catch (e) {
            toast(String(e));
          } finally {
            setBusy(false);
            onDone();
          }
        }}
      >
        저장된 음성 대화 모두 지우기
      </button>
    </div>
  );
}

/** 업그레이드 때 만든 백업 사본 — 기록 DB 형식을 바꾸기 직전에 만든 사본이라 그 뒤에 지운 대화도 남아 있다. 자동으로 지우지 않고, 여기서 확인을 받고 지운다 */
export function BackupCopiesRow({ toast }: { toast: (m: string) => void }) {
  const [st, setSt] = useState<{ count: number; bytes: number } | null>(null);
  const [busy, setBusy] = useState(false);
  const load = () => {
    api
      .backupCopies()
      .then(setSt)
      .catch(() => setSt(null));
  };
  useEffect(load, []);
  if (!st) return null;
  const mb = (st.bytes / 1024 / 1024).toFixed(1);
  return (
    <>
      <div className="set-row">
        <span>업그레이드 때 만든 백업 사본 {st.count.toLocaleString()}개{st.count > 0 ? ` · ${mb}MB` : ""}</span>
        <button
          className="btn danger"
          disabled={busy || st.count === 0}
          onClick={async () => {
            if (
              !window.confirm(
                `업그레이드 때 만든 기록 DB 사본 ${st.count}개(${mb}MB)를 이 PC 에서 지웁니다. 사본에는 그 뒤에 "기록에서 지우기"로 지운 대화도 남아 있습니다. 지금 쓰는 기록은 그대로입니다. 지울까요?`,
              )
            )
              return;
            setBusy(true);
            try {
              const r = await api.backupCopiesDelete();
              toast(`백업 사본 ${r.count}개를 지웠습니다`);
            } catch (e) {
              toast(String(e));
            } finally {
              setBusy(false);
              load();
            }
          }}
        >
          지우기…
        </button>
      </div>
      <p className="set-note small">
        기록 DB 형식을 바꾸기 직전에 만든 사본입니다(데이터 폴더의 inbox.db.bak-…). 자동으로 지우지 않으며, "기록에서 지우기"는 이 사본을 지우지 않습니다 — 여기서 지웁니다.
      </p>
    </>
  );
}

/** "기록 · 데이터 폴더" 절의 음성 대화 줄 — 수를 따로 받는다(폰 연결을 켜지 않았어도 지울 수 있게) */
function VoiceDataRow({ toast }: { toast: (m: string) => void }) {
  const [n, setN] = useState<number | null>(null);
  const load = () => {
    api
      .voiceSummary()
      .then((s) => setN(s.notes))
      .catch(() => setN(null));
  };
  useEffect(load, []);
  if (n === null) return null;
  return <VoiceClear count={n} toast={toast} onDone={load} />;
}

/** Codex — 기록(~/.codex/sessions)을 같은 목록에 모은다. 훅·설치가 필요 없다(열려 있는지는 Codex 의 잠금 파일로 본다) */
function CodexSection({ toast }: { toast: (m: string) => void }) {
  const [st, setSt] = useState<CodexStatus | null>(null);
  const load = () => {
    api.codexStatus().then(setSt).catch(() => setSt(null));
  };
  useEffect(load, []);
  return (
    <section className="set">
      <h3>Codex</h3>
      <label className="check">
        <input
          type="checkbox"
          checked={!!st?.enabled}
          disabled={!st}
          onChange={async (e) => {
            await api.setSetting("codex_enabled", e.target.checked ? 1 : 0);
            await api.rescan();
            toast(e.target.checked ? "Codex 세션도 모읍니다" : "Codex 세션을 더 모으지 않습니다 (이미 모은 것은 남습니다)");
            load();
          }}
        />
        OpenAI Codex 세션도 모아 보기
      </label>
      <label className="select-row" data-set-id="codex-oneshot">
        <span>1회성 요청(codex exec) 처리</span>
        <select
          value={oneShotValue(st?.oneshot)}
          disabled={!st}
          onChange={async (e) => {
            const v = Number(e.target.value);
            await api.setSetting(ONESHOT_CODEX_KEY, v);
            toast(oneShotToast(v));
            load();
          }}
        >
          {ONESHOT_CHOICES.map((c) => (
            <option key={c.value} value={c.value}>
              {c.label}
            </option>
          ))}
        </select>
      </label>
      <p className="set-note small">
        다른 도구·스크립트가 codex exec 로 한 번 묻고 끝내는 실행입니다. 알림만이면 세션 목록에 만들지 않고 끝났을 때 PC 알림만 띄웁니다(위 알림
        설정을 따름 · 폰엔 가지 않음). 터미널·IDE·데스크톱 앱 세션, 이 앱의 새 작업 창·폰에서 시작한 실행, 요청이 두 개 이상 이어진 대화,
        이미 목록에 있는 세션은 늘 세션입니다. 바꾸면 새로 시작하는 실행부터 따릅니다 — 이미 생긴 세션은 기록·정리의 세션 정리로 치우세요.
      </p>
      {st && (
        <p className="set-note small">
          {st.found ? `기록 폴더 ${nativePath(st.sessions_dir)} · 모은 세션 ${st.sessions}개` : `기록 폴더(${nativePath(st.sessions_dir)})가 아직 없습니다`}
          {st.live != null && st.live > 0 ? ` · 지금 열려 있는 세션 ${st.live}개` : ""}
          <br />
          {st.bin
            ? `codex ${st.version ?? ""} — ${nativePath(st.bin)}`
            : "codex 실행 파일을 찾지 못했습니다 — 모아 보기는 되지만, 말 넣기·새 작업은 Codex CLI 가 있어야 합니다"}
        </p>
      )}
      {/* 권한 고지(승인 없이 이어서 실행 · 전권 세션은 낮춤) — 접지 않는다(Note.tsx 원칙) */}
      <p className="set-note small">
        훅 설치가 필요 없습니다. 열려 있는 Codex 세션(터미널·앱)에는 보낸 말이 Codex 대기열로 바로 들어가고, 일하는 중이면 끝난 뒤에 들어갑니다.
        꺼진 세션은 codex exec 로 이어서 실행합니다 — 승인은 묻지 않고 그 세션이 쓰던 샌드박스를 씁니다(전권이던 세션은 폴더 안 쓰기로
        낮춤 · 폰 답은 폰 권한의 "꺼진 세션은 백그라운드로 이어서 실행"을 켰을 때만).
      </p>
    </section>
  );
}

const IMAGE_STATE: Record<string, string> = {
  installed: "등록됨",
  stale: "옛 경로로 등록됨 — 다시 켜면 고칩니다",
  foreign: "같은 이름의 다른 도구가 있어 손대지 않음",
  absent: "없음",
  no_tool: "Claude Code 가 없음",
  error: "확인하지 못함",
};

/** 이미지 위임(Claude 세션 → 허용 창 → Codex → 그 세션) — MCP 도구 등록·스킬 상태와 켜기/끄기.
 * "폰에서도 허용·거부"는 설정 › 폰 권한 한 곳에서 바꾼다 — 여기는 그 상태 한 줄(`phone`)과 이동(`go`)만 */
function ImageSection({ toast, phone, go }: { toast: (m: string) => void; phone?: boolean | null; go?: (id: string) => void }) {
  const [st, setSt] = useState<ImageInstall | null>(null);
  const [busy, setBusy] = useState(false);
  const load = () => {
    api.imageSettings().then(setSt).catch(() => setSt(null));
  };
  useEffect(load, []);
  return (
    <section className="set">
      <h3>이미지 위임 (Claude → Codex)</h3>
      {/* 권한·과금 고지 — 접지 않는다(Note.tsx 원칙) */}
      <p className="set-note">
        Claude Code 세션에는 이미지 생성 도구가 없습니다. 켜 두면 Claude Code 에 <strong>MCP 도구</strong>(<code>conoti-ai</code> — 사용자 범위 등록)와
        <strong> 스킬</strong>(<code>~/.claude/skills/conoti-delegate-image</code>)을 넣어, 세션이 이미지를 부탁하면 이 앱이 <strong>허용 창</strong>을 띄웁니다.
        허용하면 Codex 를 새 작업으로(셸·앱 연결·플러그인 끔 · 읽기 전용) 돌려 이미지를 만들고, 결과 파일 경로를 부탁한 그 세션에 돌려줍니다.
        <strong> ChatGPT 구독으로 로그인된 Codex 에서만</strong> 만듭니다(API 키 로그인이면 허용할 수 없음) — 구독 사용량에서 차감되고, 요청 글은 OpenAI 로 전송됩니다.
        하루 30회까지. 등록은 새로 여는 Claude Code 세션부터 보입니다.
      </p>
      <dl className="kv" data-set-id="image-status">
        <dt>MCP 도구</dt>
        <dd className={st?.mcp === "installed" ? "ok" : "warn"}>{st ? IMAGE_STATE[st.mcp] ?? st.mcp : "확인 중"}</dd>
        <dt>스킬</dt>
        <dd className={st?.skill === "installed" ? "ok" : "warn"}>{st ? IMAGE_STATE[st.skill] ?? st.skill : "확인 중"}</dd>
      </dl>
      <label className="check" data-set-id="image-toggle">
        <input
          type="checkbox"
          checked={!!st?.enabled}
          disabled={!st || busy}
          onChange={async (e) => {
            const on = e.target.checked;
            setBusy(true);
            try {
              setSt(await api.imageSetEnabled(on));
              toast(on ? "이미지 위임을 켰습니다 — 새로 여는 Claude Code 세션부터 도구가 보입니다" : "이미지 위임을 껐습니다 — 등록과 스킬을 뺐습니다");
            } catch (err) {
              toast(String(err));
              load();
            } finally {
              setBusy(false);
            }
          }}
        />
        이미지 위임 켜기
      </label>
      <PermLine label="폰에서도 허용·거부" on={phone} to="image-phone" go={go} />
      <AutoAllowBlock toast={toast} featureOn={!!st?.enabled} />
    </section>
  );
}

/**
 * 이미지 위임 › 항상 허용 — 상태 · 켜기(경고 창) · 끄기 · 최근 자동 처리(결과 폴더 열기) · 이 기능의 제한 풀기 · [모두 제한 없음].
 * 켜 둔 상태·제한 풀기는 서명한 파일에 저장돼 앱을 다시 켜도 이어진다(Rust `image_auto` · `allow_store`).
 * 켜기는 이 화면에서만 — 폰·세션·MCP 도구에는 켜는 길이 없다. 제한 풀기는 바로 바뀌고(메인 창에서만), 푼 것마다 경고 줄이 늘 보인다.
 */
export function AutoAllowBlock({ toast, featureOn, preset }: { toast: (m: string) => void; featureOn: boolean; preset?: AutoStatus }) {
  const [st, setSt] = useState<AutoStatus | null>(preset ?? null);
  const [dlg, setDlg] = useState(false);
  const [busy, setBusy] = useState(false);
  const [now, setNow] = useState(() => Date.now());
  const load = useCallback(() => {
    if (preset) return;
    api.imageAutoStatus().then(setSt).catch(() => setSt(null));
    setNow(Date.now());
  }, [preset]);
  useEffect(() => {
    load();
    if (preset) return;
    const un = listen("image-auto-changed", load);
    const t = window.setInterval(load, 30_000);
    return () => {
      un.then((f) => f());
      window.clearInterval(t);
    };
  }, [load, preset]);
  const off = async () => {
    setBusy(true);
    try {
      setSt(await api.imageAutoDisable());
      toast(AUTO_TEXT.disabled);
    } catch (e) {
      toast(String(e));
    }
    setBusy(false);
  };
  const run = async (f: () => Promise<unknown>, msg: string) => {
    setBusy(true);
    try {
      await f();
      toast(msg);
    } catch (e) {
      toast(String(e));
    }
    load();
    setBusy(false);
  };
  const on = !!st?.on;
  const limits = limitsOf(st?.limits);
  // 다시 켜기 창: 켜져 있으면 지금 값, 아니면 지난번 고른 값(없으면 창의 기본값)
  const picked = st?.on
    ? { all: st.all, sessionId: st.all ? "" : st.session_id, span: st.span, cap: st.cap ?? ("none" as const), rateOff: st.rate_off, screenOff: !!st.screen_off, unverifiedIn: !!st.unverified_in }
    : pickToDialog(st?.last);
  return (
    <div className="auto-block" data-set-id="image-auto">
      <h4 className={on ? "auto-head on" : "auto-head"}>{AUTO_TEXT.section}</h4>
      <p className="set-note small">{AUTO_TEXT.intro}</p>
      <p className="set-note small auto-loose-note">{AUTO_TEXT.looseNote}</p>
      <PersistNote note={st?.persist?.note} onClose={() => run(() => api.allowNoteClear(), "안내를 닫았습니다")} />
      <p className={on ? "auto-state on" : "auto-state"} role="status">
        {statusLine(st, now)}
      </p>
      <div className="rm-actions rm-actions-start">
        {on ? (
          <>
            <button className="btn danger" disabled={busy} onClick={off}>
              {AUTO_TEXT.disable}
            </button>
            {st?.paused && (
              <button className="btn" disabled={busy || !featureOn} onClick={() => setDlg(true)}>
                {AUTO_TEXT.reEnable}
              </button>
            )}
          </>
        ) : (
          <button className="btn" disabled={busy || !featureOn || !st} title={featureOn ? undefined : AUTO_TEXT.needFeature} onClick={() => setDlg(true)}>
            {AUTO_TEXT.enable}
          </button>
        )}
        <button className="btn" disabled={busy || !st} title={LOOSE_TEXT.presetSettings} onClick={() => run(() => api.allowPresetAll("image"), LOOSE_TEXT.presetDone)}>
          {LOOSE_TEXT.preset}
        </button>
      </div>
      <p className="set-note small">{LOOSE_TEXT.presetSettings}</p>
      <LimitFields
        task={false}
        value={limits}
        disabled={busy || !st}
        daily={st?.daily_cap ?? 30}
        open={[st?.open_per_session ?? 3, st?.open_total ?? 10]}
        cli="Codex"
        onChange={(l) => run(() => api.allowLimitsSet("image", l), LOOSE_TEXT.saved)}
      />
      <LooseList lines={st?.loose} />
      <h5 className="auto-recent-head">{AUTO_TEXT.recent}</h5>
      {st && st.recent.length > 0 ? (
        <ul className="auto-recent">
          {st.recent.map((r) => (
            <li key={r.id}>
              <span className="auto-recent-meta">
                {new Date(r.decided_ms).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" })} · {r.session_name} · {STATE_LABEL[r.state] ?? r.state}
              </span>
              <span className="auto-recent-prompt">{r.error ? `${r.prompt} — ${r.error}` : r.prompt}</span>
              <button className="btn small" disabled={!r.files.length} onClick={() => api.imageAutoReveal(r.id).catch((e) => toast(String(e)))}>
                {AUTO_TEXT.reveal}
              </button>
            </li>
          ))}
        </ul>
      ) : (
        <p className="set-note small">{AUTO_TEXT.recentEmpty}</p>
      )}
      {dlg && (
        <ImageAutoDialog
          initial={{ ...picked, limits }}
          caps={st?.caps}
          capDefault={st?.cap_default}
          daily={st?.daily_cap}
          open={[st?.open_per_session ?? 3, st?.open_total ?? 10]}
          onClose={() => setDlg(false)}
          onEnabled={(s) => {
            setSt(s);
            setDlg(false);
          }}
          toast={toast}
        />
      )}
    </div>
  );
}
