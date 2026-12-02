import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { Broom, ChevronDown, ChevronRight, Undo2, X } from "lucide-react";
import { api } from "../api";
import { fullTime } from "../format";
import { Note } from "./Note";
import {
  KIND_LABEL,
  KIND_NOTE,
  REASON_HINT,
  TIDY_DAY_CHOICES,
  TIDY_MODES,
  TIDY_SETTING,
  countLabel,
  displayName,
  emptyLine,
  groupItems,
  groupState,
  heldGroups,
  heldLine,
  initialChecks,
  isClean,
  keptLine,
  modeNote,
  reasonBadges,
  reasonLine,
  resultLine,
  subLine,
  summaryLine,
  toApply,
  toggleGroup,
  undoLine,
  type TidyAnalysis,
  type TidyApplied,
  type TidyGroup,
  type TidyKind,
  type TidyMode,
  type TidyReason,
  type TidyStatus,
  type TidyUndo,
} from "../sessionTidy";
import { quiet } from "../quiet";

interface Props {
  onClose: () => void;
  /** 보관·되돌리기로 목록이 바뀌었다(보관한 세션 id — 되돌리기면 빈 배열) — 목록을 다시 읽는다 */
  onChanged: (archived: string[]) => void;
  /** 설정 › 기록·정리 (자동 정리·기준 일수) */
  onSettings: () => void;
  toast: (m: string) => void;
}

/** 남는 까닭 배지(둘까지) — 풀리면 무엇이 바뀌는지는 풍선 도움말로 */
function ReasonBadges({ reasons }: { reasons: readonly TidyReason[] }) {
  if (!reasons.length) return null;
  const labels = reasonBadges(reasons);
  return (
    <span className="tidy-reasons">
      {labels.map((l, k) => (
        <span key={reasons[k]} className={`tidy-reason r-${reasons[k]}`} title={REASON_HINT[reasons[k]]}>
          {l}
        </span>
      ))}
    </span>
  );
}

/** 분류 머리의 "모두" 체크 — 일부만 고르면 중간 상태 */
function GroupCheck({ g, checked, onToggle, label = "모두" }: { g: TidyGroup; checked: ReadonlySet<string>; onToggle: (on: boolean) => void; label?: string }) {
  const ref = useRef<HTMLInputElement>(null);
  const st = groupState(g, checked);
  useEffect(() => {
    if (ref.current) ref.current.indeterminate = st === "some";
  }, [st]);
  return (
    <label className="check inline tidy-all">
      <input ref={ref} type="checkbox" checked={st === "all"} onChange={(e) => onToggle(e.target.checked)} />
      {label}
    </label>
  );
}

/** "세션 정리" — 규칙으로 분석한 결과를 분류별로 보여 주고, 권장대로 또는 고른 것만 보관한다(지우지 않음 · 7일 되돌리기) */
export function SessionTidyDialog({ onClose, onChanged, onSettings, toast }: Props) {
  const [data, setData] = useState<TidyAnalysis | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const [checked, setChecked] = useState<Set<string>>(new Set());
  // 빈 세션(목록에 나오지 않음)은 맨 아래 접힌 한 줄로 — 기본 체크는 켬
  const [open, setOpen] = useState<Record<TidyKind, boolean>>({ dup: true, unnamed: true, old: true, idle: false, empty: false });
  // 정리할 수 없는(남는) 세션 — 기본 접힘, 요약 아래 링크로 펼친다
  const [heldOpen, setHeldOpen] = useState(false);
  const heldRef = useRef<HTMLElement>(null);
  const showHeld = () => {
    setHeldOpen(true);
    window.requestAnimationFrame(() => heldRef.current?.scrollIntoView({ block: "start", behavior: "smooth" }));
  };
  const [busy, setBusy] = useState(false);
  const [result, setResult] = useState<TidyApplied | null>(null);
  const [undo, setUndo] = useState<TidyUndo | null>(null);

  const load = useCallback(() => {
    setErr(null);
    api
      .sessionTidyAnalyze()
      .then((a) => {
        setData(a);
        setChecked(initialChecks(a.items));
      })
      .catch((e) => setErr(String(e)));
    api
      .sessionTidyStatus(false)
      .then((s) => setUndo(s.undo))
      .catch(quiet("정리 되돌리기 상태"));
  }, []);
  useEffect(load, [load]);
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  const items = useMemo(() => data?.items ?? [], [data]);
  const groups = useMemo(() => groupItems(items), [items]);
  const recIds = useMemo(() => toApply("recommended", items, checked), [items, checked]);
  const selIds = useMemo(() => toApply("selected", items, checked), [items, checked]);

  const run = async (how: "recommended" | "selected") => {
    const ids = how === "recommended" ? recIds : selIds;
    if (!ids.length || busy) return;
    setBusy(true);
    try {
      const r = await api.sessionTidyApply(ids);
      setResult(r);
      setUndo(r.undo);
      onChanged(r.ids);
      toast(resultLine(r));
      load();
    } catch (e) {
      toast(String(e));
    } finally {
      setBusy(false);
    }
  };

  const doUndo = async () => {
    if (busy) return;
    setBusy(true);
    try {
      const r = await api.sessionTidyUndo();
      toast(
        r.result === "expired"
          ? "되돌릴 수 있는 기간(7일)이 지났습니다"
          : r.restored > 0
            ? `${r.restored}개를 목록으로 되돌렸습니다`
            : "되돌릴 정리가 없습니다",
      );
      setResult(null);
      setUndo(null);
      onChanged([]);
      load();
    } catch (e) {
      toast(String(e));
    } finally {
      setBusy(false);
    }
  };

  const toggle = (id: string, on: boolean) =>
    setChecked((c) => {
      const next = new Set(c);
      if (on) next.add(id);
      else next.delete(id);
      return next;
    });

  const undoText = undoLine(undo);

  return (
    <div className="modal-back" role="dialog" aria-modal="true" aria-labelledby="tidy-title" onClick={onClose}>
      <div className="modal tidy-dialog" onClick={(e) => e.stopPropagation()}>
        <header className="modal-head">
          <h2 id="tidy-title">세션 정리</h2>
          <button className="icon-btn" onClick={onClose} title="닫기" aria-label="닫기">
            <X size={18} />
          </button>
        </header>
        <p className="set-note tidy-lead">
          정해진 규칙으로 분석한 결과입니다(모델을 부르지 않습니다). 정리는 <strong>보관</strong>만 하고 지우지 않습니다 — 보관한 세션은 목록·폰에서 빠지고
          기록 검색에는 남으며, 새 요청이 오면 저절로 목록에 돌아옵니다. 마지막 정리는 7일 안에 되돌릴 수 있습니다. /clear 로 끝난 대화의 삭제 예약·이력
          보관은 이것과 다른 기능입니다(목록 위 "/clear 된 대화 정하기" · 설정 › 기록·정리).
        </p>

        {err && <p className="set-err">{err}</p>}
        {!data && !err && <p className="set-note">분석하는 중…</p>}

        {data && (
          <>
            <div className={`tidy-summary ${isClean(items) ? "clean" : ""}`} role="status">
              {summaryLine(items)}
            </div>
            {data.held.length > 0 && (
              <p className="set-note small tidy-held-link">
                <button className="tidy-link" onClick={showHeld} aria-controls="tidy-held">
                  {heldLine(data.held.length)}
                </button>
              </p>
            )}
            {data.excluded > 0 && (
              <p className="set-note small tidy-excluded">
                안전 조건에 걸린 {data.excluded}개는 목록에서 뺐습니다{keptLine(data.kept) ? ` (${keptLine(data.kept)})` : ""} — 이런 세션은 정리하지 않습니다.
              </p>
            )}
            {[...groups.filter((g) => g.kind !== "empty"), null, ...groups.filter((g) => g.kind === "empty")].map((g) =>
              g === null ? (
                data.held.length > 0 && (
                  <section key="held" id="tidy-held" ref={heldRef} className="tidy-group k-held">
                    <header className="tidy-group-head">
                      <button className="tidy-toggle" aria-expanded={heldOpen} onClick={() => setHeldOpen((o) => !o)}>
                        {heldOpen ? <ChevronDown size={15} /> : <ChevronRight size={15} />}
                        정리할 수 없는 세션
                        <span className="tidy-n">{data.held.length}</span>
                      </button>
                    </header>
                    {heldOpen && (
                      <>
                        <p className="set-note small tidy-note">
                          규칙상 정리하지 않는 세션입니다(체크할 수 없습니다). 배지의 까닭이 풀리면 — 고정 해제 · 결과 읽기 · 세션 종료 등 — 다음 분석에서 정리 대상이
                          됩니다. 같은 이름의 세션은 대표(가장 최근이거나 실행 중)와 함께 보입니다.
                        </p>
                        {heldGroups(data.held).map((hg, gi) => (
                          <div key={`${gi}:${hg.group ?? ""}`} className="tidy-held">
                            <div className="tidy-held-head">{hg.group ? `같은 이름: ${hg.group}` : "같은 이름 묶음이 아닌 세션"}</div>
                            <ul className="tidy-list">
                              {hg.items.map((h) => (
                                <li key={h.id} className="tidy-row held">
                                  <span className={`tidy-keep ${h.rep ? "rep" : ""}`} title={h.rep ? "같은 이름 묶음의 대표" : "정리하지 않음"}>
                                    {h.rep ? "대표" : "남김"}
                                  </span>
                                  <div className="tidy-main">
                                    <span className={`tidy-name ${h.name ? "" : "unnamed"}`}>{displayName(h)}</span>
                                    <span className="tidy-meta">{subLine(h)}</span>
                                    <ReasonBadges reasons={h.reasons} />
                                  </div>
                                </li>
                              ))}
                            </ul>
                          </div>
                        ))}
                      </>
                    )}
                  </section>
                )
              ) : (
              <section key={g.kind} className={`tidy-group k-${g.kind}`}>
                <header className="tidy-group-head">
                  <button
                    className="tidy-toggle"
                    aria-expanded={open[g.kind]}
                    onClick={() => setOpen((o) => ({ ...o, [g.kind]: !o[g.kind] }))}
                    title={g.kind === "empty" ? KIND_NOTE.empty : undefined}
                  >
                    {open[g.kind] ? <ChevronDown size={15} /> : <ChevronRight size={15} />}
                    {g.kind === "empty" ? (
                      emptyLine(g.items.length)
                    ) : (
                      <>
                        {KIND_LABEL[g.kind]}
                        <span className="tidy-n">{g.items.length}</span>
                      </>
                    )}
                  </button>
                  {g.kind !== "idle" && (
                    <GroupCheck
                      g={g}
                      checked={checked}
                      label={g.kind === "empty" ? "함께 정리" : "모두"}
                      onToggle={(on) => setChecked((c) => toggleGroup(g, c, on))}
                    />
                  )}
                </header>
                {open[g.kind] && (
                  <>
                    <p className="set-note small tidy-note">{KIND_NOTE[g.kind]}</p>
                    <ul className="tidy-list">
                      {g.items.map((it) => (
                        <li key={it.id} className={`tidy-row ${it.can_tidy && checked.has(it.id) ? "on" : ""}`}>
                          {it.can_tidy ? (
                            <input
                              type="checkbox"
                              checked={checked.has(it.id)}
                              aria-label={`${displayName(it)} 정리`}
                              onChange={(e) => toggle(it.id, e.target.checked)}
                            />
                          ) : (
                            <span className="tidy-keep" title="실행 중인 세션은 보관할 수 없습니다">
                              남기기
                            </span>
                          )}
                          <div className="tidy-main">
                            <span className={`tidy-name ${it.name ? "" : "unnamed"}`}>{displayName(it)}</span>
                            <span className="tidy-meta">{subLine(it)}</span>
                            <span className="tidy-why">{reasonLine(it, data.cfg)}</span>
                            <ReasonBadges reasons={it.reasons} />
                          </div>
                        </li>
                      ))}
                    </ul>
                  </>
                )}
              </section>
              ),
            )}
          </>
        )}

        {(result || undoText) && (
          <div className="tidy-result" role="status">
            <span>{result ? resultLine(result) : undoText}</span>
            {undoText && (
              <button className="btn small" disabled={busy} onClick={doUndo} title={undoText}>
                <Undo2 size={13} /> 되돌리기
              </button>
            )}
          </div>
        )}

        <footer className="tidy-actions">
          <button className="btn primary" disabled={busy || !recIds.length} onClick={() => run("recommended")}>
            <Broom size={14} /> 권장대로 한 번에 정리{countLabel(recIds, items)}
          </button>
          <button className="btn" disabled={busy || !selIds.length} onClick={() => run("selected")}>
            선택한 것만 정리{countLabel(selIds, items)}
          </button>
          <span className="tidy-sp" />
          <button className="btn" onClick={onClose}>
            닫기
          </button>
        </footer>
        <p className="set-note small tidy-foot">
          자동 정리와 기준 일수는{" "}
          <button className="tidy-link" onClick={onSettings}>
            설정 › 기록·정리 › 세션 정리
          </button>
          에서 바꿉니다.
        </p>
      </div>
    </div>
  );
}

/** 설정 › 기록·정리 › 세션 정리 — 자동 정리 방식 · 기준 일수 */
export function SessionTidySettings({ toast }: { toast: (m: string) => void }) {
  const [st, setSt] = useState<TidyStatus | null>(null);
  useEffect(() => {
    api
      .sessionTidyStatus(false)
      .then(setSt)
      .catch(quiet("세션 정리 상태"));
  }, []);
  // 바꾸면 지금 다시 분석해 버튼 배지를 맞춘다(보관은 하지 않는다)
  const set = async (key: string, v: number) => {
    try {
      await api.setSetting(key, v);
      setSt(await api.sessionTidyStatus(true));
    } catch (e) {
      toast(String(e));
    }
  };
  const mode: TidyMode = st?.mode ?? 1;
  const days = (key: string, label: string, value: number | undefined, fallback: number) => {
    const cur = value ?? fallback;
    const choices = TIDY_DAY_CHOICES.includes(cur) ? TIDY_DAY_CHOICES : [...TIDY_DAY_CHOICES, cur].sort((a, b) => a - b);
    return (
      <label className="select-row">
        <span>{label}</span>
        <select value={cur} onChange={(e) => set(key, Number(e.target.value))}>
          {choices.map((d) => (
            <option key={d} value={d}>
              {d}일
            </option>
          ))}
        </select>
      </label>
    );
  };
  return (
    <section className="set">
      <h3>세션 정리</h3>
      <p className="set-note">세션 목록의 끝난 세션(같은 이름의 옛 세션·이름 없는 세션 등)을 골라 <strong>보관</strong>합니다 — 지우지 않습니다. /clear 로 끝난 대화의 삭제 예약은 위 "/clear 로 끝난 대화"에서 정합니다.</p>
      <Note>
        끝난 중복·이름 없는 세션·오래된 세션과 목록에 나오지 않는 빈 세션(요청 기록 없음)을 정해진 규칙으로 골라 보관합니다(모델을 부르지 않습니다). 단추의
        개수는 목록에 보이는 세션만 셉니다. 지우지 않고, 새 요청이 오면 목록에 돌아오며, 마지막
        정리는 7일 안에 되돌릴 수 있습니다. 고정·이력 보관·실행 중·진행 중·안 읽은 결과·전달 대기·걸린 예약·반드시 답할 사항이 있는 세션은 정리하지 않습니다.
        세션 목록 위의 빗자루 단추로 엽니다.
      </Note>
      <label className="select-row" data-set-id="session-tidy-auto">
        <span>세션 자동 정리</span>
        <select value={mode} onChange={(e) => set(TIDY_SETTING.mode, Number(e.target.value))}>
          {TIDY_MODES.map((m) => (
            <option key={m.value} value={m.value}>
              {m.label}
            </option>
          ))}
        </select>
      </label>
      <p className="set-note small">{modeNote(mode)}</p>
      <div data-set-id="session-tidy-days">
        {days(TIDY_SETTING.unnamed, "이름 없는 세션 — 쓰지 않은 지", st?.cfg.unnamed_days, 7)}
        {days(TIDY_SETTING.old, "이름 있는 세션을 오래됐다고 볼 기준", st?.cfg.old_days, 14)}
        {days(TIDY_SETTING.idle, "실행 중 세션을 오래 쉰다고 볼 기준", st?.cfg.idle_days, 3)}
      </div>
      {st?.last_run && (
        <p className="set-note small">
          마지막 확인 {fullTime(st.last_run).slice(0, 16)}
          {st.last_auto
            ? ` · 마지막 자동 보관 ${st.last_auto.n}개${st.last_auto.empty ? `(빈 세션 ${st.last_auto.empty}개 포함)` : ""} · ${fullTime(st.last_auto.at).slice(0, 16)}`
            : ""}
        </p>
      )}
    </section>
  );
}
