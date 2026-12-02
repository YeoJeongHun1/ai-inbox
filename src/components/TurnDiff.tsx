import { useEffect, useMemo, useState } from "react";
import { createPortal } from "react-dom";
import { ChevronDown, ChevronRight, Columns2, FileDiff as FileDiffIcon, Rows3, X } from "lucide-react";
import { api } from "../api";
import {
  buildFileDiffs,
  DIFF_TEXT,
  fileLines,
  shownMode,
  splitRows,
  startsFolded,
  totals,
  visibleLines,
  type DiffLine,
  type FileDiff,
  type Hunk,
  type TurnEdits,
} from "../diff";
import { shortPath } from "../markdown";
import { useBoxWidth } from "../useBoxWidth";
import "../diff.css";

export type DiffMode = "unified" | "split";

const MODE_KEY = "conoti.diff.mode";

function loadMode(): DiffMode {
  try {
    return localStorage.getItem(MODE_KEY) === "split" ? "split" : "unified";
  } catch {
    return "unified";
  }
}

const SIGN: Record<DiffLine["kind"], string> = { add: "+", del: "−", ctx: " " };

function Num({ n }: { n: number | null }) {
  return <span className="df-n">{n ?? ""}</span>;
}

function UnifiedRows({ lines }: { lines: DiffLine[] }) {
  return (
    <>
      {lines.map((l, i) => (
        <div key={i} className={`df-row ${l.kind}`}>
          <Num n={l.a} />
          <Num n={l.b} />
          <span className="df-sign">{SIGN[l.kind]}</span>
          <span className="df-text">{l.text}</span>
        </div>
      ))}
    </>
  );
}

function SplitRowsView({ lines }: { lines: DiffLine[] }) {
  return (
    <>
      {splitRows(lines).map((r, i) => (
        <div key={i} className="df-split">
          <div className={`df-half ${r.left ? r.left.kind : "empty"}`}>
            <Num n={r.left?.a ?? null} />
            <span className="df-sign">{r.left ? SIGN[r.left.kind] : ""}</span>
            <span className="df-text">{r.left?.text ?? ""}</span>
          </div>
          <div className={`df-half ${r.right ? r.right.kind : "empty"}`}>
            <Num n={r.right?.b ?? null} />
            <span className="df-sign">{r.right ? SIGN[r.right.kind] : ""}</span>
            <span className="df-text">{r.right?.text ?? ""}</span>
          </div>
        </div>
      ))}
    </>
  );
}

function HunkView({ h, mode }: { h: Hunk; mode: DiffMode }) {
  const [all, setAll] = useState(false);
  const { lines, hidden } = visibleLines(h, all);
  return (
    <div className="df-hunk">
      {h.head && <div className="df-hunk-h">{h.head}</div>}
      <div className="df-code" role="table">
        {mode === "split" ? <SplitRowsView lines={lines} /> : <UnifiedRows lines={lines} />}
      </div>
      {hidden > 0 && (
        <button className="df-more" onClick={() => setAll(true)}>
          {DIFF_TEXT.more(hidden)}
        </button>
      )}
    </div>
  );
}

/** 파일 하나 — 머리(경로·+/−·도구)를 누르면 접고 편다. 경로는 늘 보인다(전체 경로는 title) */
export function FileView({ f, cwd, mode, folded: start }: { f: FileDiff; cwd: string | null; mode: DiffMode; folded: boolean }) {
  const [folded, setFolded] = useState(start);
  const n = fileLines(f);
  return (
    <section className={`df-file ${f.kind}`}>
      <button className="df-file-h" aria-expanded={!folded} onClick={() => setFolded((v) => !v)} title={f.path}>
        {folded ? <ChevronRight size={14} aria-hidden /> : <ChevronDown size={14} aria-hidden />}
        <span className="df-path">{shortPath(f.path, cwd)}</span>
        {f.moveTo && <span className="df-move">{DIFF_TEXT.moved(shortPath(f.moveTo, cwd))}</span>}
        <span className="df-stat">
          <b className="add">+{f.added}</b> <b className="del">−{f.removed}</b>
        </span>
        <span className="df-tools">{f.tools.join(" · ")}</span>
        {folded && <span className="df-fold">{DIFF_TEXT.fold(n)}</span>}
      </button>
      {!folded && f.hunks.map((h, i) => <HunkView key={i} h={h} mode={mode} />)}
    </section>
  );
}

/** diff 본문(순수 렌더) — 기록 기준 안내 · 합계 · 파일들 · `narrow` = 나란히를 골랐지만 칸이 좁아 통합으로 그리는 중 */
export function DiffView({ edits, mode, narrow = false, boxRef }: { edits: TurnEdits; mode: DiffMode; narrow?: boolean; boxRef?: (el: HTMLDivElement | null) => void }) {
  const files = useMemo(() => buildFileDiffs(edits.ops), [edits]);
  const t = totals(files);
  return (
    <div className="df-view" ref={boxRef}>
      <p className="df-basis">{DIFF_TEXT.basis}</p>
      {narrow && files.length > 0 && (
        <p className="df-basis" role="note">
          {DIFF_TEXT.splitNarrow}
        </p>
      )}
      {edits.missing && <p className="df-missing">{edits.missing}</p>}
      {!edits.missing && files.length === 0 && <p className="df-missing">{DIFF_TEXT.none}</p>}
      {edits.clipped && <p className="df-missing">{DIFF_TEXT.clipped}</p>}
      {files.length > 0 && <p className="df-sum">{DIFF_TEXT.sum(t)}</p>}
      {files.map((f) => (
        <FileView key={f.path} f={f} cwd={edits.cwd} mode={mode} folded={startsFolded(f, files.length)} />
      ))}
    </div>
  );
}

/** 요청 하나의 변경 창 — 열 때 기록을 다시 읽는다(Rust `turn_edits`) */
export function TurnDiffDialog({ turnId, onClose }: { turnId: number; onClose: () => void }) {
  const [edits, setEdits] = useState<TurnEdits | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const [mode, setMode] = useState<DiffMode>(loadMode);
  // diff 칸 폭 — 나란히가 칸당 SPLIT_MIN_COL 을 못 넘으면 통합으로 그린다(고른 값은 그대로, 넓히면 돌아간다)
  const [viewRef, viewW] = useBoxWidth<HTMLDivElement>();
  const shown = shownMode(mode, viewW);
  useEffect(() => {
    let live = true;
    api
      .turnEdits(turnId)
      .then((e) => live && setEdits(e))
      .catch((e) => live && setErr(String(e)));
    return () => {
      live = false;
    };
  }, [turnId]);
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        onClose();
      }
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [onClose]);
  const pick = (m: DiffMode) => {
    setMode(m);
    try {
      localStorage.setItem(MODE_KEY, m);
    } catch {
      // 저장소를 못 쓰면 이번 창에서만
    }
  };
  return (
    <div className="modal-back" role="dialog" aria-modal="true" aria-label={DIFF_TEXT.title} onMouseDown={(e) => e.target === e.currentTarget && onClose()}>
      <div className="modal df-dialog">
        <header className="modal-head">
          <h2>
            <FileDiffIcon size={17} aria-hidden /> {DIFF_TEXT.title}
          </h2>
          <div className="df-modes" role="group" aria-label="보기">
            <button className={mode === "unified" ? "on" : ""} aria-pressed={mode === "unified"} onClick={() => pick("unified")}>
              <Rows3 size={14} aria-hidden /> {DIFF_TEXT.unified}
            </button>
            <button className={mode === "split" ? "on" : ""} aria-pressed={mode === "split"} onClick={() => pick("split")}>
              <Columns2 size={14} aria-hidden /> {DIFF_TEXT.split}
            </button>
          </div>
          <button className="icon-btn" title={DIFF_TEXT.close} onClick={onClose}>
            <X size={18} />
          </button>
        </header>
        {err ? <p className="df-missing">{err}</p> : edits ? <DiffView edits={edits} mode={shown} narrow={shown !== mode} boxRef={viewRef} /> : <p className="df-loading">{DIFF_TEXT.loading}</p>}
      </div>
    </div>
  );
}

/** 결과 칸 "바뀐 파일" 머리 옆 단추 — 누르면 변경 창 */
export function DiffButton({ turnId }: { turnId: number }) {
  const [open, setOpen] = useState(false);
  return (
    <>
      <button className="df-open" onClick={() => setOpen(true)} title={DIFF_TEXT.basis}>
        <FileDiffIcon size={12} aria-hidden /> {DIFF_TEXT.button}
      </button>
      {/* 대화 칸 안에서 열려도 창 전체를 덮게 body 로 띄운다 */}
      {open && createPortal(<TurnDiffDialog turnId={turnId} onClose={() => setOpen(false)} />, document.body)}
    </>
  );
}
