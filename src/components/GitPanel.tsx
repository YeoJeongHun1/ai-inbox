import { useCallback, useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { Columns2, GitBranch, RefreshCw, Rows3, TriangleAlert, X } from "lucide-react";
import { writeText } from "@tauri-apps/plugin-clipboard-manager";
import { listen } from "@tauri-apps/api/event";
import { FileView, type DiffMode } from "./TurnDiff";
import { CommitBox, CommitConfirmView, CommitDoneView, HookFailView } from "./GitCommit";
import { WorktreeSection } from "./GitWorktree";
import { tryCopy } from "../clipboard";
import { listBurst } from "../listBurst";
import { gitApi, type CommitOutcome, type GitDiff, type GitFile, type GitView, type UndoOutcome } from "../gitApi";
import {
  dismissFailure,
  failureFor,
  failureText,
  GIT_TEXT,
  keepListed,
  KIND_LABEL,
  KIND_MARK,
  oneAtATime,
  parseGitDiff,
  rememberFailure,
  repoName,
  selectable,
  toggle,
  withBusy,
} from "../gitPanel";
import { shownMode } from "../diff";
import { useBoxWidth } from "../useBoxWidth";
import "../diff.css";
import "../git.css";

const MODE_KEY = "conoti.diff.mode";

function loadMode(): DiffMode {
  try {
    return localStorage.getItem(MODE_KEY) === "split" ? "split" : "unified";
  } catch {
    return "unified";
  }
}

/** 머리 — 저장소 · 브랜치 · 앞섬/뒤처짐 */
export function GitHead({ view }: { view: GitView | null }) {
  if (!view || view.state !== "ok") return null;
  const ab = [view.ahead ? `↑${view.ahead}` : "", view.behind ? `↓${view.behind}` : ""].filter(Boolean).join(" ");
  return (
    <div className="git-head" title={view.root ?? undefined}>
      <span className="git-repo">{repoName(view.root)}</span>
      <span className="git-branch">
        <GitBranch size={13} aria-hidden /> {view.detached ? `분리된 HEAD${view.oid ? ` ${view.oid}` : ""}` : (view.branch ?? "")}
      </span>
      {view.initial && <span className="git-pill">첫 커밋 전</span>}
      {ab && (
        <span className="git-ab" title={view.upstream ? `${view.upstream} 대비` : undefined}>
          {ab}
        </span>
      )}
      {view.upstream && !ab && <span className="git-up">{view.upstream} 와 같음</span>}
    </div>
  );
}

/** 읽는 중 · 시간 초과 · 저장소 아님 같은 상태 줄 */
export function GitStateNote({ view, loading, error, onCancel, onRetry }: { view: GitView | null; loading: boolean; error: string | null; onCancel: () => void; onRetry: () => void }) {
  if (loading) {
    return (
      <p className="git-note" aria-live="polite">
        {GIT_TEXT.loading}{" "}
        <button className="text-btn" onClick={onCancel}>
          {GIT_TEXT.cancel}
        </button>
      </p>
    );
  }
  if (error) return <p className="git-note err">{error}</p>;
  if (!view) return null;
  switch (view.state) {
    case "timeout":
    case "canceled":
      return (
        <p className="git-note warn" role="status">
          {view.state === "timeout" ? GIT_TEXT.timeout : GIT_TEXT.canceled}{" "}
          <button className="text-btn" onClick={onRetry}>
            {GIT_TEXT.retry}
          </button>
        </p>
      );
    case "none":
    case "outside":
    case "missing":
    case "nogit":
      return <p className="git-note quiet">{GIT_TEXT[view.state]}</p>;
    case "error":
      return <p className="git-note err">{view.message ?? "git 이 실패했습니다"}</p>;
    default:
      return null;
  }
}

/** 파일 한 줄 — 고르기 칸(`onToggle` 이 있을 때만) · 종류 · 경로 */
export function GitFileRow({
  f,
  focused,
  onFocus,
  picked,
  onToggle,
}: {
  f: GitFile;
  focused: boolean;
  onFocus: (path: string) => void;
  picked?: boolean;
  onToggle?: (path: string) => void;
}) {
  return (
    <li className={`git-file k-${f.kind}${focused ? " on" : ""}`}>
      {onToggle && (
        <input
          type="checkbox"
          checked={!!picked}
          disabled={!f.selectable}
          aria-label={`${f.path} 고르기`}
          onChange={() => onToggle(f.path)}
        />
      )}
      <button className="git-file-btn" onClick={() => onFocus(f.path)} title={`${KIND_LABEL[f.kind]} · ${f.xy}`} aria-pressed={focused}>
        <span className={`git-mark k-${f.kind}`} aria-label={KIND_LABEL[f.kind]}>
          {KIND_MARK[f.kind]}
        </span>
        <span className="git-path">{f.path}</span>
        {f.staged && <span className="git-pill">{GIT_TEXT.staged}</span>}
      </button>
    </li>
  );
}

export function GitFileList({
  view,
  focus,
  onFocus,
  picked,
  onToggle,
}: {
  view: GitView;
  focus: string | null;
  onFocus: (path: string) => void;
  picked?: ReadonlySet<string>;
  onToggle?: (path: string) => void;
}) {
  if (view.files.length === 0) return <p className="git-note quiet">{GIT_TEXT.clean}</p>;
  return (
    <>
      {view.truncated && <p className="git-note warn">{GIT_TEXT.truncated(view.files.length)}</p>}
      <ul className="git-files" aria-label="바뀐 파일">
        {view.files.map((f) => (
          <GitFileRow key={f.path} f={f} focused={focus === f.path} onFocus={onFocus} picked={picked?.has(f.path)} onToggle={onToggle} />
        ))}
      </ul>
    </>
  );
}

/** 오른쪽 diff — 요청별 변경 보기와 같은 파일 화면 · `narrow` = 나란히를 골랐지만 칸이 좁아 통합으로 그리는 중 */
export function GitDiffPane({ diff, file, root, mode, loading, narrow = false }: { diff: GitDiff | null; file: GitFile | null; root: string | null; mode: DiffMode; loading: boolean; narrow?: boolean }) {
  if (!file) return <p className="git-note quiet">{GIT_TEXT.diffPick}</p>;
  if (loading || !diff) return <p className="git-note">{GIT_TEXT.loading}</p>;
  if (diff.state !== "ok") return <p className="git-note warn">{diff.state === "error" ? (diff.message ?? "diff 를 읽지 못했습니다") : diff.state === "timeout" ? GIT_TEXT.timeout : GIT_TEXT.canceled}</p>;
  return (
    <div className="git-diff">
      {narrow && !file.dir && !diff.binary && (
        <p className="git-note quiet" role="note">
          {GIT_TEXT.splitNarrow}
        </p>
      )}
      {diff.redacted && (
        <p className="git-note warn" role="note">
          <TriangleAlert size={13} aria-hidden /> {GIT_TEXT.redacted}
        </p>
      )}
      {diff.truncated && !file.dir && <p className="git-note warn">{GIT_TEXT.diffTruncated}</p>}
      {file.dir ? (
        <>
          <p className="git-note">{GIT_TEXT.listing(diff.listing.length, diff.truncated)}</p>
          <ul className="git-listing">
            {diff.listing.map((p) => (
              <li key={p}>{p}</li>
            ))}
          </ul>
        </>
      ) : diff.binary ? (
        <p className="git-note">{GIT_TEXT.binary}</p>
      ) : (
        <FileView key={file.path} f={parseGitDiff(diff.text, file.path, KIND_LABEL[file.kind])} cwd={root} mode={mode} folded={false} />
      )}
    </div>
  );
}

/** git 창 — 열 때 상태를 읽는다(5초 제한 · 취소 · 다시) */
export function GitDialog({ sessionId, onClose }: { sessionId: string; onClose: () => void }) {
  const [view, setView] = useState<GitView | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [focus, setFocus] = useState<string | null>(null);
  const [diff, setDiff] = useState<GitDiff | null>(null);
  const [diffLoading, setDiffLoading] = useState(false);
  const [mode, setMode] = useState<DiffMode>(loadMode);
  const seq = useRef(0);
  const busyRef = useRef(false);
  // diff 칸 폭 — 나란히가 칸당 SPLIT_MIN_COL 을 못 넘으면 통합으로 그린다(요청별 변경 보기와 같은 측정)
  const [mainRef, mainW] = useBoxWidth<HTMLDivElement>();
  // 커밋 — 고르기는 기본으로 비어 있다(전부 stage 하지 않는다)
  const [picked, setPicked] = useState<Set<string>>(() => new Set());
  const [message, setMessage] = useState("");
  const [confirm, setConfirm] = useState(false);
  const [running, setRunning] = useState(false);
  const [fail, setFail] = useState<CommitOutcome | null>(null);
  const [undoRes, setUndoRes] = useState<UndoOutcome | "kept" | null>(null);
  const [copied, setCopied] = useState<boolean | null>(null);
  const [done, setDone] = useState<CommitOutcome | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [wtTick, setWtTick] = useState(0);

  const load = useCallback(async () => {
    const n = ++seq.current;
    // 펼쳐 둔 워크트리 칸도 같이 다시 읽는다(접혀 있으면 펼 때 읽는다)
    setWtTick((t) => t + 1);
    setLoading(true);
    busyRef.current = true;
    setError(null);
    try {
      const v = await gitApi.status(sessionId);
      if (n !== seq.current) return;
      setView(v);
      setFocus((f) => (f && v.files.some((x) => x.path === f) ? f : null));
      setPicked((p) => keepListed(p, v.files));
      // 닫지 않은 훅 실패는 다시 열어도 그대로 보인다
      setFail((cur) => cur ?? failureFor(v.root));
    } catch (e) {
      if (n === seq.current) setError(String(e));
    } finally {
      if (n === seq.current) {
        setLoading(false);
        busyRef.current = false;
      }
    }
  }, [sessionId]);

  useEffect(() => {
    void load();
    return () => {
      // 닫을 때 아직 읽는 중이면 끊는다
      if (busyRef.current) void gitApi.cancel().catch(() => {});
    };
  }, [load]);

  useEffect(() => {
    if (!focus) {
      setDiff(null);
      return;
    }
    let live = true;
    setDiffLoading(true);
    gitApi
      .fileDiff(sessionId, focus)
      .then((d) => live && setDiff(d))
      .catch((e) => live && setDiff({ path: focus, state: "error", message: String(e), text: "", listing: [], binary: false, truncated: false, redacted: false }))
      .finally(() => live && setDiffLoading(false));
    return () => {
      live = false;
    };
  }, [focus, sessionId, view]);

  // 일하는 세션 때문에 커밋이 막힌 동안만 — 세션 목록 갱신 신호(inbox-changed)가 오면 상태를 다시 읽어 막힘 표시만 옮긴다.
  // 일이 끝나면 [새로 고침] 없이 단추가 풀린다(커밋 명령은 실행 직전에 Rust 가 다시 확인한다). 신호는 1.5초 창으로 묶는다
  const busyOn = view?.state === "ok" && !!view.busy;
  useEffect(() => {
    if (!busyOn) return;
    let live = true;
    const recheck = oneAtATime(async () => {
      const n = seq.current;
      if (!live || busyRef.current) return; // 읽는 중이면 그 결과가 막힘도 바꾼다
      const v = await gitApi.status(sessionId);
      if (live && n === seq.current) setView((cur) => withBusy(cur, v));
    });
    const burst = listBurst(recheck, 1500, {
      set: (fn, ms) => window.setTimeout(fn, ms),
      clear: (id) => window.clearTimeout(id),
    });
    const un = listen("inbox-changed", () => burst.fire());
    return () => {
      live = false;
      burst.cancel();
      void un.then((f) => f()).catch(() => {});
    };
  }, [busyOn, sessionId]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        // 확인 창이 떠 있으면 그것만 닫는다
        if (confirm) {
          if (!running) setConfirm(false);
        } else onClose();
      }
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [onClose, confirm, running]);

  const doCommit = async () => {
    if (!view?.root) return;
    const root = view.root;
    setRunning(true);
    setNotice(null);
    setDone(null);
    try {
      const out = await gitApi.commit(sessionId, [...picked], message);
      setConfirm(false);
      if (out.state === "done") {
        setDone(out);
        setPicked(new Set());
        setMessage("");
      } else if (out.state === "blocked") {
        setNotice(out.reason);
      } else {
        // 훅 실패·시간 초과 — 닫을 때까지 남긴다(stage 는 자동으로 되돌리지 않는다)
        rememberFailure(root, out);
        setFail(out);
        setUndoRes(null);
        setCopied(null);
      }
    } catch (e) {
      setConfirm(false);
      setNotice(String(e));
    } finally {
      setRunning(false);
      void load();
    }
  };
  const doUndo = async () => {
    if (!fail?.undo) return;
    try {
      setUndoRes(await gitApi.unstage(sessionId, fail.undo));
    } catch (e) {
      setUndoRes({ state: "error", message: String(e), paths: [] });
    }
    void load();
  };
  const closeFail = () => {
    if (view?.root) dismissFailure(view.root);
    setFail(null);
    setUndoRes(null);
    setCopied(null);
  };
  const copyFail = async () => {
    if (fail) setCopied(await tryCopy(failureText(fail), writeText));
  };
  const all = view ? selectable(view.files) : [];
  const allPicked = all.length > 0 && all.every((f) => picked.has(f.path));

  const pick = (m: DiffMode) => {
    setMode(m);
    try {
      localStorage.setItem(MODE_KEY, m);
    } catch {
      // 저장소를 못 쓰면 이번 창에서만
    }
  };
  const file = view?.files.find((f) => f.path === focus) ?? null;
  const shown = shownMode(mode, mainW);

  return (
    <div className="modal-back" role="dialog" aria-modal="true" aria-label={GIT_TEXT.title} onMouseDown={(e) => e.target === e.currentTarget && onClose()}>
      <div className="modal df-dialog git-dialog">
        <header className="modal-head">
          <h2>
            <GitBranch size={17} aria-hidden /> {GIT_TEXT.title}
          </h2>
          <div className="df-modes" role="group" aria-label="보기">
            <button className={mode === "unified" ? "on" : ""} aria-pressed={mode === "unified"} onClick={() => pick("unified")}>
              <Rows3 size={14} aria-hidden /> 통합
            </button>
            <button className={mode === "split" ? "on" : ""} aria-pressed={mode === "split"} onClick={() => pick("split")}>
              <Columns2 size={14} aria-hidden /> 나란히
            </button>
          </div>
          <button className="icon-btn" title={GIT_TEXT.refresh} onClick={() => void load()} disabled={loading}>
            <RefreshCw size={16} />
          </button>
          <button className="icon-btn" title={GIT_TEXT.close} onClick={onClose}>
            <X size={18} />
          </button>
        </header>
        <div className="git-body">
          <div className="git-side">
            <GitHead view={view} />
            <GitStateNote view={view} loading={loading} error={error} onCancel={() => void gitApi.cancel()} onRetry={() => void load()} />
            {view?.state === "ok" && view.busy && (
              <p className="git-note warn" role="status">
                <TriangleAlert size={13} aria-hidden /> {view.busy}
              </p>
            )}
            {fail && <HookFailView fail={fail} undo={undoRes} copied={copied} onCopy={() => void copyFail()} onUndo={() => void doUndo()} onKeep={() => setUndoRes("kept")} onClose={closeFail} />}
            {done && <CommitDoneView done={done} />}
            {notice && <p className="git-note err">{notice}</p>}
            {view?.state === "ok" && view.files.length > 0 && (
              <div className="git-row">
                <span className="git-why grow">{GIT_TEXT.pickHint}</span>
                <button className="text-btn" disabled={all.length === 0 || running} onClick={() => setPicked(allPicked ? new Set() : new Set(all.map((f) => f.path)))}>
                  {allPicked ? GIT_TEXT.none_ : GIT_TEXT.all}
                </button>
              </div>
            )}
            {view?.state === "ok" && <GitFileList view={view} focus={focus} onFocus={setFocus} picked={picked} onToggle={(p) => setPicked((s) => toggle(s, p))} />}
            {view?.state === "ok" && view.files.length > 0 && <CommitBox view={view} picked={picked} message={message} running={running} onMessage={setMessage} onAsk={() => setConfirm(true)} />}
            {view?.state === "ok" && <WorktreeSection sessionId={sessionId} refresh={wtTick} />}
          </div>
          <div className="git-main" ref={mainRef}>
            <GitDiffPane diff={diff} file={file} root={view?.root ?? null} mode={shown} loading={diffLoading} narrow={shown !== mode} />
          </div>
        </div>
        {confirm && view?.state === "ok" && (
          <div className="git-overlay" onMouseDown={(e) => e.target === e.currentTarget && !running && setConfirm(false)}>
            <CommitConfirmView view={view} picked={picked} message={message} running={running} onGo={() => void doCommit()} onBack={() => setConfirm(false)} />
          </div>
        )}
      </div>
    </div>
  );
}

/** 대화 머리 단추 — 누르면 git 창 */
export function GitButton({ sessionId }: { sessionId: string }) {
  const [open, setOpen] = useState(false);
  return (
    <>
      <button className="icon-btn" title={GIT_TEXT.buttonTitle} aria-label={GIT_TEXT.button} onClick={() => setOpen(true)}>
        <GitBranch size={17} />
      </button>
      {open && createPortal(<GitDialog sessionId={sessionId} onClose={() => setOpen(false)} />, document.body)}
    </>
  );
}
