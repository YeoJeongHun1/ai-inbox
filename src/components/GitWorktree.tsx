import { useEffect, useMemo, useState } from "react";
import { FolderGit2 } from "lucide-react";
import { gitApi, type WorktreeAdded, type WorktreeView } from "../gitApi";
import { folderFromBranch, folderProblem, GIT_TEXT, openReloader } from "../gitPanel";

/** 워크트리 목록 — 정리 제안은 문구로만(지우는 단추 없음) */
export function WorktreeListView({ wt }: { wt: WorktreeView }) {
  if (wt.state !== "ok") return <p className="git-note quiet">{wt.message ?? (wt.state === "timeout" ? GIT_TEXT.timeout : "워크트리 목록을 읽지 못했습니다")}</p>;
  return (
    <ul className="git-wt-list">
      {wt.items.map((w) => (
        <li key={w.path} className="git-wt-item">
          <span className="git-path" title={w.path}>
            {w.path}
          </span>
          <span className="git-row">
            <code>{w.branch ?? (w.detached ? "분리된 HEAD" : "")}</code>
            {w.main && <span className="git-pill">{GIT_TEXT.wtMain}</span>}
            {w.current && <span className="git-pill">{GIT_TEXT.wtCurrent}</span>}
            {w.locked && <span className="git-pill">{GIT_TEXT.wtLocked}</span>}
          </span>
          {w.suggest && <span className="git-note quiet">정리 제안: {w.suggest}</span>}
        </li>
      ))}
    </ul>
  );
}

/** 새 워크트리 칸 — 새 브랜치 이름과 폴더 이름 한 칸(만들 곳은 고정) */
export function WorktreeForm({
  wt,
  branch,
  folder,
  running,
  result,
  onBranch,
  onFolder,
  onAdd,
}: {
  wt: WorktreeView;
  branch: string;
  folder: string;
  running: boolean;
  result: WorktreeAdded | null;
  onBranch: (b: string) => void;
  onFolder: (f: string) => void;
  onAdd: () => void;
}) {
  const problem = branch.trim() ? folderProblem(folder) : "새 브랜치 이름을 쓰세요";
  return (
    <div className="git-wt-form">
      <label>
        {GIT_TEXT.wtBranch}
        <input value={branch} onChange={(e) => onBranch(e.currentTarget.value)} disabled={running} spellCheck={false} placeholder="feat/새-작업" />
      </label>
      <label>
        {GIT_TEXT.wtFolder}
        <input value={folder} onChange={(e) => onFolder(e.currentTarget.value)} disabled={running} spellCheck={false} />
      </label>
      {wt.base && folder && !problem && <span className="git-wt-where">{GIT_TEXT.wtWhere(wt.base, folder)}</span>}
      <span className="git-why">{GIT_TEXT.wtFrom(wt.from)}</span>
      <div className="git-row">
        <span className="git-why grow">{problem ?? ""}</span>
        <button className="text-btn" disabled={!!problem || running || wt.state !== "ok"} onClick={onAdd}>
          <FolderGit2 size={14} aria-hidden /> {running ? "만드는 중…" : GIT_TEXT.wtAdd}
        </button>
      </div>
      {result?.state === "done" && result.path && <p className="git-note ok">{GIT_TEXT.wtMade(result.path)}</p>}
      {result && result.state !== "done" && (
        <div className="git-note err" role="alert">
          {result.reason}
          {result.command && (
            <>
              <br />
              <code>{result.command}</code>
              {result.code != null && ` (종료 코드 ${result.code})`}
            </>
          )}
          {result.stderr.trim() && <pre className="git-out">{result.stderr}</pre>}
        </div>
      )}
    </div>
  );
}

/**
 * git 창 아래 접힌 칸 — 펼칠 때마다 목록을 읽고, 펼쳐 있으면 git 창의 [새로 고침]마다(`refresh` 가 바뀔 때) 다시 읽는다.
 * 다시 읽는 동안은 옛 목록을 그대로 둔다(깜빡이지 않게).
 */
export function WorktreeSection({ sessionId, refresh = 0 }: { sessionId: string; refresh?: number }) {
  const [wt, setWt] = useState<WorktreeView | null>(null);
  const [branch, setBranch] = useState("");
  const [folder, setFolder] = useState("");
  const [folderTouched, setFolderTouched] = useState(false);
  const [running, setRunning] = useState(false);
  const [result, setResult] = useState<WorktreeAdded | null>(null);
  const loader = useMemo(
    () => openReloader(() => gitApi.worktrees(sessionId), setWt, (e) => setWt({ state: "error", message: String(e), items: [], base: null, from: null })),
    [sessionId],
  );
  useEffect(() => {
    loader.refresh();
  }, [refresh, loader]);
  const load = () => loader.refresh();
  const add = async () => {
    setRunning(true);
    setResult(null);
    try {
      const r = await gitApi.worktreeAdd(sessionId, branch.trim(), folder);
      setResult(r);
      if (r.state === "done") {
        setBranch("");
        setFolder("");
        setFolderTouched(false);
      }
    } catch (e) {
      setResult({ state: "failed", reason: String(e), path: null, branch: null, command: null, code: null, stderr: "" });
    } finally {
      setRunning(false);
      void load();
    }
  };
  return (
    <details className="git-wt" onToggle={(e) => loader.toggle(e.currentTarget.open)}>
      <summary>{GIT_TEXT.worktrees}</summary>
      {!wt ? (
        <p className="git-note">{GIT_TEXT.loading}</p>
      ) : (
        <>
          <WorktreeListView wt={wt} />
          <WorktreeForm
            wt={wt}
            branch={branch}
            folder={folder}
            running={running}
            result={result}
            onBranch={(b) => {
              setBranch(b);
              if (!folderTouched) setFolder(folderFromBranch(b));
            }}
            onFolder={(f) => {
              setFolder(f);
              setFolderTouched(true);
            }}
            onAdd={() => void add()}
          />
        </>
      )}
    </details>
  );
}
