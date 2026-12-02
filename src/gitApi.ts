/**
 * 작업 폴더 git 패널 — Rust `git` 모듈 명령(데스크톱 전용 · 폰으로 나가지 않는다).
 * 로컬 커밋까지만 있다(푸시·풀·원격 쓰기·메시지 자동 생성 없음). 워크트리는 만들기만 한다.
 */
import { invoke } from "@tauri-apps/api/core";

export type GitFileKind = "modified" | "added" | "deleted" | "untracked" | "conflict";

export interface GitFile {
  /** 저장소 뿌리 기준 경로(추적 안 된 폴더는 `/` 로 끝남) */
  path: string;
  kind: GitFileKind;
  /** index 에 이미 올라간 변경이 있다 */
  staged: boolean;
  unstaged: boolean;
  xy: string;
  dir: boolean;
  sub: boolean;
  selectable: boolean;
}

export type GitViewState = "ok" | "none" | "outside" | "missing" | "nogit" | "timeout" | "canceled" | "error";

export interface GitView {
  state: GitViewState;
  message: string | null;
  root: string | null;
  branch: string | null;
  detached: boolean;
  initial: boolean;
  oid: string | null;
  upstream: string | null;
  ahead: number | null;
  behind: number | null;
  files: GitFile[];
  truncated: boolean;
  /** 실행 중이라 커밋을 막는 까닭 */
  busy: string | null;
  /** 저장소 상태(병합 중·충돌·분리된 HEAD)로 막는 까닭 */
  blocked: string | null;
  elapsed_ms: number;
}

export interface GitDiff {
  path: string;
  state: "ok" | "timeout" | "canceled" | "error";
  message: string | null;
  text: string;
  listing: string[];
  binary: boolean;
  truncated: boolean;
  /** 시크릿처럼 보이는 값을 가렸다 */
  redacted: boolean;
}

export interface CommitOutcome {
  state: "done" | "blocked" | "failed" | "timeout";
  reason: string | null;
  oid: string | null;
  branch: string | null;
  command: string | null;
  code: number | null;
  stdout: string;
  stderr: string;
  staged: string[];
  undo: number | null;
}

export interface UndoOutcome {
  state: "done" | "stale" | "gone" | "error";
  message: string | null;
  paths: string[];
}

export interface WorktreeItem {
  path: string;
  head: string | null;
  branch: string | null;
  main: boolean;
  detached: boolean;
  locked: boolean;
  prunable: boolean;
  head_time: number | null;
  current: boolean;
  /** 정리 제안 문구 — 지우는 단추는 없다 */
  suggest: string | null;
}

export interface WorktreeView {
  state: "ok" | "none" | "timeout" | "error";
  message: string | null;
  items: WorktreeItem[];
  base: string | null;
  from: string | null;
}

export interface WorktreeAdded {
  state: "done" | "blocked" | "failed";
  reason: string | null;
  path: string | null;
  branch: string | null;
  command: string | null;
  code: number | null;
  stderr: string;
}

export const gitApi = {
  status: (sessionId: string) => invoke<GitView>("git_status", { sessionId }),
  cancel: () => invoke<void>("git_cancel"),
  fileDiff: (sessionId: string, path: string) => invoke<GitDiff>("git_file_diff", { sessionId, path }),
  commit: (sessionId: string, paths: string[], message: string) => invoke<CommitOutcome>("git_commit", { sessionId, paths, message }),
  unstage: (sessionId: string, undo: number) => invoke<UndoOutcome>("git_unstage", { sessionId, undo }),
  worktrees: (sessionId: string) => invoke<WorktreeView>("git_worktrees", { sessionId }),
  worktreeAdd: (sessionId: string, branch: string, folder: string) => invoke<WorktreeAdded>("git_worktree_add", { sessionId, branch, folder }),
};
