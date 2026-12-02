import { useEffect, useRef } from "react";
import { Copy, GitCommitHorizontal, TriangleAlert, X } from "lucide-react";
import type { CommitOutcome, GitView, UndoOutcome } from "../gitApi";
import { commitGate, confirmNotes, GIT_TEXT, type Gate } from "../gitPanel";

/** 메시지 칸 + [커밋…] — 막히면 단추를 끄고 까닭을 보인다 */
export function CommitBox({
  view,
  picked,
  message,
  running,
  onMessage,
  onAsk,
}: {
  view: GitView;
  picked: ReadonlySet<string>;
  message: string;
  running: boolean;
  onMessage: (m: string) => void;
  onAsk: () => void;
}) {
  const gate: Gate = commitGate(view, picked, message, running);
  return (
    <div className="git-commit">
      <textarea value={message} placeholder={GIT_TEXT.messagePh} aria-label={GIT_TEXT.messagePh} onChange={(e) => onMessage(e.currentTarget.value)} disabled={running} />
      <div className="git-row">
        <span className="git-why grow" role="status">
          {gate.reason ?? `${picked.size}개 파일`}
        </span>
        <button className="text-btn" disabled={!gate.ok} title={gate.reason ?? undefined} onClick={onAsk}>
          <GitCommitHorizontal size={15} aria-hidden /> {GIT_TEXT.commit}
        </button>
      </div>
    </div>
  );
}

/** 확인 창 — 브랜치 · 커밋할 파일 · 메시지 · 주의. 여기서만 커밋이 실행된다 */
export function CommitConfirmView({
  view,
  picked,
  message,
  running,
  onGo,
  onBack,
}: {
  view: GitView;
  picked: ReadonlySet<string>;
  message: string;
  running: boolean;
  onGo: () => void;
  onBack: () => void;
}) {
  const go = useRef<HTMLButtonElement>(null);
  useEffect(() => go.current?.focus(), []);
  const files = view.files.filter((f) => picked.has(f.path));
  const notes = confirmNotes(view, picked);
  const gate = commitGate(view, picked, message, running);
  return (
    <div className="git-confirm" role="alertdialog" aria-modal="true" aria-label={GIT_TEXT.confirmTitle}>
      <h3>
        <GitCommitHorizontal size={15} aria-hidden /> {GIT_TEXT.confirmTitle}
      </h3>
      <dl className="git-kv">
        <dt>저장소</dt>
        <dd>
          <code>{view.root}</code>
        </dd>
        <dt>브랜치</dt>
        <dd>
          <code>{view.branch ?? "(없음)"}</code>
        </dd>
        <dt>파일 {files.length}개</dt>
        <dd>
          <ul className="git-picked">
            {files.map((f) => (
              <li key={f.path}>
                {f.path} <span className="git-why">({f.kind === "untracked" ? "새 파일" : f.kind === "deleted" ? "삭제" : f.kind === "added" ? "추가" : "수정"})</span>
              </li>
            ))}
          </ul>
        </dd>
        <dt>메시지</dt>
        <dd>
          <p className="git-msg">{message.trimEnd()}</p>
        </dd>
      </dl>
      {notes.map((n) => (
        <p key={n} className="git-note warn">
          {n}
        </p>
      ))}
      <p className="git-note quiet">{GIT_TEXT.confirmScope}</p>
      {!gate.ok && <p className="git-note err">{gate.reason}</p>}
      <div className="git-row">
        <span className="grow" />
        <button className="text-btn" onClick={onBack} disabled={running}>
          {GIT_TEXT.confirmBack}
        </button>
        <button ref={go} className="text-btn git-go" onClick={onGo} disabled={!gate.ok}>
          {running ? "커밋하는 중…" : GIT_TEXT.confirmGo}
        </button>
      </div>
    </div>
  );
}

/** 훅 실패 패널 — 사용자가 닫을 때까지 남는다. 명령 · 종료 코드 · 출력 전문(복사) · stage 되돌리기 물음 */
export function HookFailView({
  fail,
  undo,
  copied,
  onCopy,
  onUndo,
  onKeep,
  onClose,
}: {
  fail: CommitOutcome;
  /** 되돌리기 결과(물음에 답한 뒤) — null 이면 아직 묻는 중 · "kept" 는 그대로 두기를 골랐다 */
  undo: UndoOutcome | "kept" | null;
  copied: boolean | null;
  onCopy: () => void;
  onUndo: () => void;
  onKeep: () => void;
  onClose: () => void;
}) {
  return (
    <section className="git-fail" role="alert" aria-label={GIT_TEXT.hookTitle}>
      <h3>
        <TriangleAlert size={15} aria-hidden /> {GIT_TEXT.hookTitle}
        <button className="icon-btn" title={GIT_TEXT.close} aria-label={GIT_TEXT.close} onClick={onClose}>
          <X size={15} />
        </button>
      </h3>
      <p className="git-note">{fail.reason}</p>
      <dl className="git-kv">
        <dt>명령</dt>
        <dd>
          <code>{fail.command ?? "(없음)"}</code>
        </dd>
        <dt>종료 코드</dt>
        <dd>
          <code>{fail.code ?? (fail.state === "timeout" ? "시간 제한으로 끊음" : "없음")}</code>
        </dd>
      </dl>
      {fail.stderr.trim() && <pre className="git-out" aria-label="stderr">{fail.stderr}</pre>}
      {fail.stdout.trim() && <pre className="git-out" aria-label="stdout">{fail.stdout}</pre>}
      <div className="git-row">
        <button className="text-btn" onClick={onCopy}>
          <Copy size={14} aria-hidden /> {GIT_TEXT.copy}
        </button>
        {copied === true && <span className="git-why">{GIT_TEXT.copied}</span>}
        {copied === false && <span className="git-why">복사하지 못했습니다 — 위 글을 직접 골라 복사하세요</span>}
      </div>
      {fail.undo != null && undo === null && (
        <div className="git-row">
          <span className="git-note grow">{GIT_TEXT.undoAsk(fail.staged.length)}</span>
          <button className="text-btn" onClick={onUndo}>
            {GIT_TEXT.undo}
          </button>
          <button className="text-btn" onClick={onKeep}>
            {GIT_TEXT.keep}
          </button>
        </div>
      )}
      {undo === "kept" && <p className="git-note quiet">{GIT_TEXT.kept}</p>}
      {undo !== null && undo !== "kept" && <p className={`git-note ${undo.state === "done" ? "ok" : "warn"}`}>{undo.state === "done" ? GIT_TEXT.undone : (undo.message ?? "되돌리지 못했습니다")}</p>}
    </section>
  );
}

/** 커밋 성공 알림 — 훅이 남긴 출력이 있으면 접어서 */
export function CommitDoneView({ done }: { done: CommitOutcome }) {
  const out = [done.stderr, done.stdout].filter((s) => s.trim()).join("\n");
  return (
    <div className="git-note ok" role="status">
      {GIT_TEXT.done(done.oid, done.branch)} · 파일 {done.staged.length}개
      {out && (
        <details>
          <summary>훅·git 출력</summary>
          <pre className="git-out">{out}</pre>
        </details>
      )}
    </div>
  );
}
