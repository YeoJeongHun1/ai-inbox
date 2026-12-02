import { useCallback, useEffect, useId, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { TriangleAlert } from "lucide-react";
import { api, type AutoSessionPick, type DelegateAutoStatus, type DelegateAutoWarning, type DelegateRec, type DelegateSettings as Settings, type Limits } from "../api";
import { AGENT_LABEL, CODEX_CFG_TEXT as CC, DAUTO_TEXT as A, DRATE_OFF, DSPAN_LABEL, INSTALL_LABEL, canEnableDelegate, codexCfgNoteLine, dautoBarLine, dautoStatusLine, recLine } from "../delegate";
import { AUTO_TEXT, STATE_LABEL, isLoose, type CapPick } from "../imageAuto";
import { LOOSE_TEXT, depthLabel, limitsOf, pickToDialog, presetPick } from "../loose";
import { ExtraFields, LimitFields, LooseList, PersistNote } from "./LooseFields";
import { useTrapFocus } from "./RemoteSheet";
import { PermLine } from "./SetLinks";
import { TopLayer } from "./TopLayer";

/**
 * 설정 › 위임·사용량 › 작업 위임(Claude ↔ Codex) — 두 방향 켜기/끄기(등록·스킬) · 분담 자동 선택 · 분담 규칙표와 지금 추천 · 작업 항상 허용.
 * "폰에서도 허용·거부"는 설정 › 폰 권한 한 곳에서 바꾼다 — 여기는 그 상태 한 줄(`phone`)과 이동(`go`)만.
 * 기능은 기본 꺼짐. 켜는 것은 이 화면에서만 — 판단·검사는 Rust(`delegate_job`·`delegate_auto`·`delegate_policy`)가 다시 한다.
 */
export function DelegateSection({ toast, phone, go }: { toast: (m: string) => void; phone?: boolean | null; go?: (id: string) => void }) {
  const [st, setSt] = useState<Settings | null>(null);
  const [busy, setBusy] = useState(false);
  const [kind, setKind] = useState("review");
  const [caller, setCaller] = useState<"claude" | "codex">("claude");
  const [rec, setRec] = useState<DelegateRec | null>(null);
  /** Codex → Claude 켜기 확인(설정 파일 MCP 절 다시 쓰기 경고) */
  const [askCodex, setAskCodex] = useState(false);
  const load = () => {
    api.delegateSettings().then(setSt).catch(() => setSt(null));
  };
  useEffect(load, []);
  useEffect(() => {
    api.delegateRecommend(kind, caller).then(setRec).catch(() => setRec(null));
  }, [kind, caller]);
  const set = async (which: "claude" | "codex" | "auto_pick" | "codex_notify", on: boolean, msg: string) => {
    setBusy(true);
    try {
      const next = await api.delegateSet(which, on);
      setSt(next);
      const note = which === "codex" ? codexCfgNoteLine(next.codex_cfg?.note) : "";
      toast(note ? `${msg} · ${note}` : msg);
    } catch (e) {
      toast(String(e));
      load();
    } finally {
      setBusy(false);
    }
  };
  const label = (s: string | undefined) => (s ? INSTALL_LABEL[s] ?? s : "확인 중");
  return (
    <section className="set">
      <h3>작업 위임 (Claude ↔ Codex)</h3>
      {/* 권한·과금·전송 고지 — 접지 않는다(Note.tsx 원칙) */}
      <p className="set-note">
        한 세션이 다른 쪽 AI 에 작업 하나(검토·분석·코드 초안·요약·계획·한국어 글·번역)를 맡깁니다. 요청마다 이 PC(또는 기기 관리 권한이 있는 폰)에서 <strong>허용</strong>해야 실행하고,
        위임받은 쪽은 <strong>도구·셸·웹·이 PC 의 파일 없이</strong>(파일 첨부는 앱이 읽어 준 것만) 글로만 답합니다. 결과는 앱 데이터 폴더의 파일로만 돌아옵니다.
        Codex 는 <strong>ChatGPT 구독 로그인</strong>, Claude 는 <strong>claude.ai 구독 로그인</strong>일 때만 실행합니다
        {limitsOf(st?.limits).api_key ? <strong>(지금은 API 키 과금 허용 — API 키·다른 공급자 로그인도 실행)</strong> : "(API 키·다른 공급자면 허용할 수 없음 — 아래 작업 항상 허용의 제한 풀기에서 'API 키 과금 허용'을 고르면 실행)"}.
        요청 글·자료·첨부는 맡기는 쪽 회사로 전송됩니다. 위임 깊이 {depthLabel(limitsOf(st?.limits).depth)}.{" "}
        {limitsOf(st?.limits).daily_off ? `하루 실행 상한 없음(오늘 ${st?.used_today ?? 0}회).` : `하루 ${st?.daily_cap ?? 20}회까지(오늘 ${st?.used_today ?? 0}회).`}
      </p>
      <dl className="kv" data-set-id="delegate-status">
        <dt>Claude Code 등록</dt>
        <dd className={st?.install.claude_mcp === "installed" ? "ok" : "warn"}>{label(st?.install.claude_mcp)}</dd>
        <dt>Claude Code 스킬</dt>
        <dd className={st?.install.claude_skill === "installed" ? "ok" : "warn"}>{label(st?.install.claude_skill)}</dd>
        <dt>Codex 등록</dt>
        <dd className={st?.install.codex_mcp === "installed" ? "ok" : "warn"}>{label(st?.install.codex_mcp)}</dd>
        <dt>Codex 스킬</dt>
        <dd className={st?.install.codex_skill === "installed" ? "ok" : "warn"}>{label(st?.install.codex_skill)}</dd>
      </dl>
      <label className="check" data-set-id="delegate-claude">
        <input
          type="checkbox"
          checked={!!st?.flags.claude}
          disabled={!st || busy}
          onChange={(e) => set("claude", e.target.checked, e.target.checked ? "Claude → Codex 작업 위임을 켰습니다 — 새로 여는 Claude Code 세션부터 도구가 보입니다" : "Claude → Codex 작업 위임을 껐습니다")}
        />
        Claude → Codex 켜기 (Claude Code 세션이 Codex 에 맡김)
      </label>
      <label className="check" data-set-id="delegate-codex">
        <input
          type="checkbox"
          checked={!!st?.flags.codex || askCodex}
          disabled={!st || busy}
          onChange={(e) => {
            if (e.target.checked) {
              setAskCodex(true);
              return;
            }
            setAskCodex(false);
            if (st?.flags.codex) set("codex", false, "Codex → Claude 작업 위임을 껐습니다 — Codex 등록·스킬을 뺐습니다");
          }}
        />
        Codex → Claude 켜기 (Codex 세션이 Claude 에 맡김 — <code>codex mcp add</code> 로 등록)
      </label>
      <p className="rm-danger-note codex-cfg-warn" data-set-id="delegate-codex-cfg">
        <TriangleAlert size={14} aria-hidden />
        <span>{CC.warn}</span>
      </p>
      {askCodex && !st?.flags.codex && (
        <div className="auto-warn codex-cfg-confirm" role="alert">
          <p>{CC.confirm}</p>
          {st?.codex_cfg && <p className="set-note small">{CC.where(st.codex_cfg.dir, st.codex_cfg.count, st.codex_cfg.keep)}</p>}
          <div className="rm-actions rm-actions-start">
            <button
              className="btn danger"
              disabled={busy}
              onClick={() => {
                setAskCodex(false);
                set("codex", true, "Codex → Claude 작업 위임을 켰습니다 — Codex 에 conoti-ai 를 등록했습니다(새 Codex 세션부터)");
              }}
            >
              {CC.confirmOk}
            </button>
            <button className="btn" disabled={busy} onClick={() => setAskCodex(false)}>
              {CC.cancel}
            </button>
          </div>
        </div>
      )}
      {st?.codex_cfg && (
        <p className="set-note small codex-cfg-where">
          {CC.where(st.codex_cfg.dir, st.codex_cfg.count, st.codex_cfg.keep)}
          {codexCfgNoteLine(st.codex_cfg.note) && (
            <>
              <br />
              <strong>{codexCfgNoteLine(st.codex_cfg.note)}</strong>
            </>
          )}
        </p>
      )}
      <p className="set-note small">
        Codex 는 어느 스레드가 부탁했는지 MCP 도구에 알려 주지 않아, Codex 가 낸 요청은 허용 창에서 늘 "세션 확인 안 됨"으로 보이고 작업 항상 허용의 기본 대상이 아닙니다(켜기 창에서
        'Codex 요청 포함'을 고르면 대상). 결과는 도구 응답·상태 조회·결과 파일로 갑니다. Claude 실행은 <code>claude -p --safe-mode</code>(CLAUDE.md·훅·MCP·스킬 끔 · 도구 없음 · 세션
        저장 안 함)입니다. 위임 깊이를 2 이상으로 고르면 위임받은 실행에 이 앱의 위임 도구만 붙이며, 그때 Claude 는 안전 모드 대신 설정 출처 없음·훅·스킬·CLAUDE.md 끔으로 실행합니다.
      </p>
      <label className="check" data-set-id="delegate-codex-notify">
        <input
          type="checkbox"
          checked={!!st?.codex_notify}
          disabled={!st || busy}
          onChange={(e) =>
            set(
              "codex_notify",
              e.target.checked,
              e.target.checked ? "Codex 위임 결과를 요청한 대화에 알려 줍니다(대화 기록으로 확인한 경우만)" : "Codex 위임 결과를 대화에 넣지 않습니다 — 상태 조회·결과 파일로만",
            )
          }
        />
        Codex 위임 결과를 대화에 알려 주기 (기본 켬)
      </label>
      <p className="set-note small">
        켜 두면 앱이 Codex 가 남기는 대화 기록에서 <strong>요청 ID 를 돌려받은 도구 호출이 정확히 한 대화에 있고 시각·작업 폴더가 맞을 때만</strong> 그 대화를 요청한 대화로 봅니다.
        그 대화가 Codex 터미널에서 열려 쉬는 중일 때만 앱이 지은 고정 문구(요청 ID·상태·결과 파일 위치 · 참고 자료 경고)를 대기열로 넣습니다 — 원 요청 글·다른 모델의 출력은 넣지 않고,
        닫힌 대화를 이어서 실행하지 않으며, Codex 가 상태 조회로 이미 가져갔으면 넣지 않습니다. Codex 데스크톱 앱 대화에는 아직 넣지 않습니다(PC 알림만).
        이 확인은 결과 알림에만 쓰고 허용·항상 허용 판단에는 쓰지 않습니다.
      </p>
      <PermLine label="폰에서도 허용·거부" on={phone} to="delegate-phone" go={go} />

      <h4>분담 정책</h4>
      <p className="set-note small">
        종류별로 맡기기 좋은 쪽(아래 규칙)과 두 도구의 남은 사용량(5시간·주간 중 보고된 한도 — 설정 › 구독 사용량)으로 <strong>추천</strong>합니다. 어느 한쪽이라도 사용량 값이 없으면 추천하지 않고
        까닭을 말합니다. 세션은 <code>recommend_delegate</code> 로 추천을 물을 수 있고, 허용 창에도 추천이 보입니다.
      </p>
      <table className="dlg-rules" data-set-id="delegate-rules">
        <thead>
          <tr>
            <th>종류</th>
            <th>맡기기 좋은 쪽</th>
            <th>근거</th>
          </tr>
        </thead>
        <tbody>
          {st?.rules.map((r) => (
            <tr key={r.kind}>
              <td>{r.label}</td>
              <td>{r.pref ? AGENT_LABEL[r.pref] : "남은 사용량으로"}</td>
              <td>{r.why}</td>
            </tr>
          ))}
        </tbody>
      </table>
      <div className="set-row dlg-rec" data-set-id="delegate-recommend">
        <select aria-label="요청한 쪽" value={caller} onChange={(e) => setCaller(e.target.value as "claude" | "codex")}>
          <option value="claude">Claude 세션이 물으면</option>
          <option value="codex">Codex 세션이 물으면</option>
        </select>
        <select aria-label="종류" value={kind} onChange={(e) => setKind(e.target.value)}>
          {st?.rules.map((r) => (
            <option key={r.kind} value={r.kind}>
              {r.label}
            </option>
          ))}
        </select>
        <span className="set-note small" role="status">
          {rec ? recLine(rec) : "…"}
        </span>
      </div>
      <label className="check" data-set-id="delegate-autopick">
        <input
          type="checkbox"
          checked={!!st?.flags.auto_pick}
          disabled={!st || busy}
          onChange={(e) => set("auto_pick", e.target.checked, e.target.checked ? "분담 자동 선택을 켰습니다 — 정책이 '직접 하라'면 요청하지 않고 세션에 돌려줍니다" : "분담 자동 선택을 껐습니다 — 추천만 보입니다")}
        />
        분담 자동 선택 — 세션이 <code>pick: "auto"</code> 로 부탁하면, 정책이 "요청한 쪽이 직접"일 때 맡기지 않고 바로 돌려줍니다(허용을 대신하지 않습니다)
      </label>
      <DelegateAutoBlock toast={toast} featureOn={!!st?.flags.claude || !!st?.flags.codex} onLimits={load} />
    </section>
  );
}

/** 작업 항상 허용 — 상태 · 켜기(경고 창) · 끄기 · 최근 자동 처리 · 이 기능의 제한 풀기(위임 깊이 포함) · [모두 제한 없음].
 * 켜 둔 상태·제한 풀기는 서명한 파일에 저장돼 앱을 다시 켜도 이어진다 */
export function DelegateAutoBlock({ toast, featureOn, preset, onLimits }: { toast: (m: string) => void; featureOn: boolean; preset?: DelegateAutoStatus; onLimits?: () => void }) {
  const [st, setSt] = useState<DelegateAutoStatus | null>(preset ?? null);
  const [dlg, setDlg] = useState(false);
  const [busy, setBusy] = useState(false);
  const [now, setNow] = useState(() => Date.now());
  const load = useCallback(() => {
    if (preset) return;
    api.delegateAutoStatus().then(setSt).catch(() => setSt(null));
    setNow(Date.now());
  }, [preset]);
  useEffect(() => {
    load();
    if (preset) return;
    const un = listen("delegate-auto-changed", load);
    const t = window.setInterval(load, 30_000);
    return () => {
      un.then((f) => f());
      window.clearInterval(t);
    };
  }, [load, preset]);
  const off = async () => {
    setBusy(true);
    try {
      setSt(await api.delegateAutoDisable());
      toast(A.disabled);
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
    onLimits?.();
    setBusy(false);
  };
  const on = !!st?.on;
  const limits = limitsOf(st?.limits);
  const picked = st?.on
    ? {
        all: st.all,
        sessionId: st.all ? "" : st.session_id,
        span: st.span,
        cap: st.cap ?? ("none" as const),
        rateOff: st.rate_off,
        files: st.files,
        screenOff: !!st.screen_off,
        unverifiedIn: !!st.unverified_in,
        writeIn: !!st.write_in,
        codexIn: !!st.codex_in,
      }
    : pickToDialog(st?.last);
  return (
    <div className="auto-block" data-set-id="delegate-auto">
      <h4 className={on ? "auto-head on" : "auto-head"}>{A.section}</h4>
      <p className="set-note small">{A.intro}</p>
      <p className="set-note small auto-loose-note">{AUTO_TEXT.looseNote}</p>
      <PersistNote note={st?.persist?.note} onClose={() => run(() => api.allowNoteClear(), "안내를 닫았습니다")} />
      <p className={on ? "auto-state on" : "auto-state"} role="status">
        {dautoStatusLine(st, now)}
      </p>
      <div className="rm-actions rm-actions-start">
        {on ? (
          <>
            <button className="btn danger" disabled={busy} onClick={off}>
              {A.disable}
            </button>
            {st?.paused && (
              <button className="btn" disabled={busy || !featureOn} onClick={() => setDlg(true)}>
                {A.reEnable}
              </button>
            )}
          </>
        ) : (
          <button className="btn" disabled={busy || !featureOn || !st} title={featureOn ? undefined : A.needFeature} onClick={() => setDlg(true)}>
            {A.enable}
          </button>
        )}
        <button className="btn" disabled={busy || !st} title={LOOSE_TEXT.presetSettings} onClick={() => run(() => api.allowPresetAll("task"), LOOSE_TEXT.presetDone)}>
          {LOOSE_TEXT.preset}
        </button>
      </div>
      <p className="set-note small">{LOOSE_TEXT.presetSettings}</p>
      <LimitFields
        task
        value={limits}
        disabled={busy || !st}
        daily={st?.daily_cap ?? 20}
        open={[st?.open_per_session ?? 2, st?.open_total ?? 6]}
        cli="Codex·Claude Code"
        onChange={(l) => run(() => api.allowLimitsSet("task", l), LOOSE_TEXT.saved)}
      />
      <LooseList lines={st?.loose} />
      <h5 className="auto-recent-head">{A.recent}</h5>
      {st && st.recent.length > 0 ? (
        <ul className="auto-recent">
          {st.recent.map((r) => (
            <li key={r.id}>
              <span className="auto-recent-meta">
                {new Date(r.decided_ms).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" })} · {r.session_name} · {STATE_LABEL[r.state] ?? r.state}
              </span>
              <span className="auto-recent-prompt">{r.error ? `${r.task} — ${r.error}` : r.task}</span>
              <button className="btn small" disabled={!r.result} onClick={() => api.delegateReveal(r.id).catch((e) => toast(String(e)))}>
                {A.reveal}
              </button>
            </li>
          ))}
        </ul>
      ) : (
        <p className="set-note small">{A.recentEmpty}</p>
      )}
      {dlg && (
        <DelegateAutoDialog
          caps={st?.caps}
          capDefault={st?.cap_default}
          daily={st?.daily_cap}
          open={[st?.open_per_session ?? 2, st?.open_total ?? 6]}
          initial={{ ...picked, limits }}
          onClose={() => setDlg(false)}
          onEnabled={(s) => {
            setSt(s);
            setDlg(false);
            onLimits?.();
          }}
          toast={toast}
        />
      )}
    </div>
  );
}

/**
 * 작업 항상 허용 켜기 창 — 세션 범위 · 작업 범위(글만 / 글+파일) · 기간(1시간 · 8시간 · 무기한) · 하루 상한(무제한 포함) · 과속 방지(기본 켬)를 고르고,
 * Rust 가 준 더 강한 경고를 읽은 뒤 확인 문구를 직접 입력해야 켜진다(붙여넣기·끌어 놓기 받지 않음). Esc = 취소. 같은 검사를 Rust `delegate_auto_enable` 이 다시 한다
 */
export function DelegateAutoDialog({
  caps = [3, 5, 10],
  capDefault = 5,
  daily = 20,
  open = [2, 6],
  initial,
  preset,
  onClose,
  onEnabled,
  toast,
}: {
  caps?: number[];
  capDefault?: number;
  daily?: number;
  open?: [number, number];
  /** 처음 고른 값(다시 켜기 · 지난번 고른 값 · 시험) — cap "none" = 무제한 */
  initial?: {
    all?: boolean;
    sessionId?: string;
    span?: string;
    cap?: CapPick;
    rateOff?: boolean;
    files?: boolean;
    screenOff?: boolean;
    unverifiedIn?: boolean;
    writeIn?: boolean;
    codexIn?: boolean;
    limits?: Limits;
  };
  preset?: { warning?: DelegateAutoWarning; sessions?: AutoSessionPick[] };
  onClose: () => void;
  onEnabled: (s: DelegateAutoStatus) => void;
  toast: (m: string) => void;
}) {
  type DSpan = "1h" | "8h" | "forever";
  const spanOk = (v: string | undefined): v is DSpan => v === "1h" || v === "8h" || v === "forever";
  const [all, setAll] = useState(!!initial?.all);
  const [files, setFiles] = useState(!!initial?.files);
  const [sessionId, setSessionId] = useState(initial?.sessionId ?? "");
  const [span, setSpan] = useState<DSpan>(spanOk(initial?.span) ? initial.span : "1h");
  const [cap, setCap] = useState<CapPick>(initial?.cap ?? capDefault);
  const [rateOff, setRateOff] = useState(!!initial?.rateOff);
  const [screenOff, setScreenOff] = useState(!!initial?.screenOff);
  const [unverifiedIn, setUnverifiedIn] = useState(!!initial?.unverifiedIn);
  const [writeIn, setWriteIn] = useState(!!initial?.writeIn);
  const [codexIn, setCodexIn] = useState(!!initial?.codexIn);
  const [limits, setLimits] = useState<Limits>(limitsOf(initial?.limits));
  const [typed, setTyped] = useState("");
  const [warning, setWarning] = useState<DelegateAutoWarning | null>(preset?.warning ?? null);
  const [sessions, setSessions] = useState<AutoSessionPick[]>(preset?.sessions ?? []);
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  const box = useRef<HTMLDivElement>(null);
  const titleId = useId();
  const descId = useId();
  const typeId = useId();
  useTrapFocus(box, onClose);
  useEffect(() => {
    if (preset?.sessions) return;
    api.imageAutoSessions().then(setSessions).catch(() => setSessions([]));
  }, [preset?.sessions]);
  const unlimited = cap === "none";
  const capNum = typeof cap === "number" ? cap : capDefault;
  const limKey = `${limits.daily_off}${limits.open_off}${limits.api_key}${limits.depth}`;
  // 경고 글은 범위·상한·파일 범위·기간·과속 방지·더 푼 것·제한 풀기에 따라 Rust 가 짓는다 — 바뀌면 다시 받고 친 문구를 비운다
  useEffect(() => {
    setTyped("");
    if (preset?.warning) return;
    setWarning(null);
    api
      .delegateAutoWarning(all, capNum, files, span, unlimited, rateOff, { screen_off: screenOff, unverified_in: unverifiedIn, write_in: writeIn, codex_in: codexIn, limits })
      .then(setWarning)
      .catch(() => setWarning(null));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [all, capNum, files, span, unlimited, rateOff, screenOff, unverifiedIn, writeIn, codexIn, limKey, preset?.warning]);
  const allOff = () => {
    const p = presetPick(true);
    setAll(p.all);
    setFiles(true);
    setSpan("forever");
    setCap("none");
    setRateOff(true);
    setScreenOff(true);
    setUnverifiedIn(true);
    setWriteIn(true);
    setCodexIn(true);
    setLimits({ daily_off: true, open_off: true, api_key: true, depth: 0 });
  };
  const phrase = warning?.phrase ?? "";
  const ok = canEnableDelegate({ all, sessionId, typed, phrase, warned: !!warning, busy });
  const submit = async () => {
    if (!ok) return;
    setBusy(true);
    setErr(null);
    try {
      const s = await api.delegateAutoEnable({
        all,
        session_id: all ? null : sessionId,
        span,
        cap: capNum,
        unlimited,
        rate_off: rateOff,
        files,
        screen_off: screenOff,
        unverified_in: unverifiedIn,
        write_in: writeIn,
        codex_in: codexIn,
        limits,
        typed,
      });
      toast(A.enabled);
      onEnabled(s);
    } catch (e) {
      setErr(String(e));
    }
    setBusy(false);
  };
  return (
    <TopLayer>
      <div className="modal-back urgent" role="presentation">
        <div ref={box} className="modal auto-dlg" role="alertdialog" aria-modal="true" aria-labelledby={titleId} aria-describedby={descId}>
          <h3 id={titleId} className="img-req-head">
            <TriangleAlert size={18} aria-hidden /> {A.dialogTitle}
          </h3>
          <p className="set-note small">{A.intro}</p>
          <div className="rm-actions rm-actions-start loose-preset">
            <button className="btn" onClick={allOff}>
              {LOOSE_TEXT.preset}
            </button>
            <span className="set-note small">{LOOSE_TEXT.presetDialog}</span>
          </div>
          <fieldset className="auto-field">
            <legend>{A.scope}</legend>
            <label className="check">
              <input type="radio" name="dauto-scope" checked={!all} onChange={() => setAll(false)} data-autofocus />
              {A.scopeSession}
            </label>
            {!all && (
              <select className="auto-session" aria-label="세션" value={sessionId} onChange={(e) => setSessionId(e.target.value)}>
                <option value="">{sessions.length ? "세션을 고르세요" : "고를 수 있는 Claude Code 세션이 없습니다"}</option>
                {sessions.map((s) => (
                  <option key={s.id} value={s.id}>
                    {(s.name || `세션 ${s.id.slice(0, 6)}`) + (s.live ? " · 열림" : "")}
                  </option>
                ))}
              </select>
            )}
            <label className="check">
              <input type="radio" name="dauto-scope" checked={all} onChange={() => setAll(true)} />
              {A.scopeAll}
            </label>
          </fieldset>
          <fieldset className="auto-field auto-row">
            <legend>{A.work}</legend>
            <label className="check inline">
              <input type="radio" name="dauto-work" checked={!files} onChange={() => setFiles(false)} />
              {A.workText}
            </label>
            <label className="check inline">
              <input type="radio" name="dauto-work" checked={files} onChange={() => setFiles(true)} />
              {A.workFiles}
            </label>
          </fieldset>
          <fieldset className="auto-field auto-row">
            <legend>{A.span}</legend>
            {(["1h", "8h", "forever"] as const).map((v) => (
              <label key={v} className="check inline">
                <input type="radio" name="dauto-span" checked={span === v} onChange={() => setSpan(v)} />
                {DSPAN_LABEL[v]}
              </label>
            ))}
          </fieldset>
          <label className="auto-field auto-cap">
            {A.cap}{" "}
            <select value={String(cap)} onChange={(e) => setCap(e.target.value === "none" ? "none" : Number(e.target.value))}>
              {caps.map((c) => (
                <option key={c} value={c}>
                  {c}회
                </option>
              ))}
              <option value="none">{AUTO_TEXT.capNone}</option>
            </select>
          </label>
          <fieldset className="auto-field">
            <legend>{AUTO_TEXT.rate}</legend>
            <label className="check">
              <input type="checkbox" checked={rateOff} onChange={(e) => setRateOff(e.target.checked)} />
              {DRATE_OFF}
            </label>
          </fieldset>
          {rateOff && (
            <p className="rm-danger-note auto-rate-warn" role="alert">
              <TriangleAlert size={14} aria-hidden />
              <span>{AUTO_TEXT.rateWarn}</span>
            </p>
          )}
          {(span === "forever" || unlimited) && (
            <p className="rm-danger-note auto-loose-note" role="alert">
              <TriangleAlert size={14} aria-hidden />
              <span>{AUTO_TEXT.looseNote}</span>
            </p>
          )}
          <ExtraFields
            task
            screenOff={screenOff}
            unverifiedIn={unverifiedIn}
            writeIn={writeIn}
            codexIn={codexIn}
            onChange={(o) => {
              setScreenOff(o.screenOff);
              setUnverifiedIn(o.unverifiedIn);
              setWriteIn(o.writeIn);
              setCodexIn(o.codexIn);
            }}
          />
          <LimitFields task value={limits} onChange={setLimits} daily={daily} open={open} cli="Codex·Claude Code" />
          <div id={descId} className="auto-warn" role="alert">
            <strong className="auto-warn-title">{A.warnTitle}</strong>
            {warning?.strong.map((s) => (
              <p key={s} className="auto-warn-strong">
                {s}
              </p>
            ))}
            {isLoose({ span, cap, rateOff, screenOff, unverifiedIn, writeIn, codexIn, limits }, true) &&
              warning?.loose?.map((l) => (
                <p key={l} className="auto-warn-strong auto-warn-loose">
                  {l}
                </p>
              ))}
            {warning ? (
              <ol>
                {warning.lines.map((l) => (
                  <li key={l}>{l}</li>
                ))}
              </ol>
            ) : (
              <p>…</p>
            )}
          </div>
          {warning && <p className="set-note small">{warning.limits}</p>}
          <label className="auto-type" htmlFor={typeId}>
            {phrase ? A.typeLabel(phrase) : "…"}
          </label>
          <input
            id={typeId}
            className="auto-type-input"
            value={typed}
            autoComplete="off"
            autoCorrect="off"
            spellCheck={false}
            disabled={!warning}
            onChange={(e) => setTyped(e.target.value)}
            onPaste={(e) => e.preventDefault()}
            onDrop={(e) => e.preventDefault()}
            onKeyDown={(e) => {
              if (e.key === "Enter" && !e.nativeEvent.isComposing) submit();
            }}
          />
          {err && (
            <p className="rm-danger-note">
              <TriangleAlert size={14} aria-hidden />
              <span>{err}</span>
            </p>
          )}
          <div className="rm-actions rm-actions-start">
            <button className="btn danger" disabled={!ok} onClick={submit}>
              {A.confirm}
            </button>
            <button className="btn" onClick={onClose}>
              {A.cancel}
            </button>
          </div>
        </div>
      </div>
    </TopLayer>
  );
}

/** 작업 항상 허용이 켜져 있거나 멈춘 동안 메인 창 맨 위 띠 — [끄기]는 확인 없이 바로 */
export function DelegateAutoBarView({ status, now, onOff, onOpen }: { status: DelegateAutoStatus | null; now: number; onOff: () => void; onOpen: () => void }) {
  if (!status?.on) return null;
  return (
    <div className={status.paused ? "auto-bar dlg paused" : "auto-bar dlg"} role="status">
      <TriangleAlert size={15} aria-hidden />
      <span className="auto-bar-text">{dautoBarLine(status, now)}</span>
      <button className="btn" onClick={onOpen}>
        {A.open}
      </button>
      <button className="btn danger" onClick={onOff}>
        {A.disable}
      </button>
    </div>
  );
}

export function DelegateAutoBar(p: { status: DelegateAutoStatus | null; onOff: () => void; onOpen: () => void }) {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (!p.status?.on) return;
    const t = window.setInterval(() => setNow(Date.now()), 30_000);
    return () => window.clearInterval(t);
  }, [p.status?.on]);
  if (!p.status?.on) return null;
  return (
    <TopLayer>
      <DelegateAutoBarView {...p} now={now} />
    </TopLayer>
  );
}
