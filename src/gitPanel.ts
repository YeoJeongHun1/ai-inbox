/**
 * 작업 폴더 git 패널 — 순수 함수(DOM·React 없음).
 *
 * - git 통합 diff 글 → `diff.ts` 의 파일 diff(요청별 변경 보기와 같은 화면으로 그린다)
 * - 커밋 단추를 열지 막을지와 그 까닭(실행 중 · 저장소 상태 · 고른 파일 없음 · 메시지 없음)
 * - 고르기는 기본으로 **아무것도 고르지 않는다**(전부 stage 하지 않는다)
 * - 훅 실패 기록은 저장소별로 사용자가 닫을 때까지 남는다(패널을 닫았다 열어도)
 */
import { DIFF_TEXT, type DiffLine, type FileDiff, type FileKind, type Hunk } from "./diff.ts";
import type { CommitOutcome, GitFile, GitFileKind, GitView } from "./gitApi";

export const KIND_LABEL: Record<GitFileKind, string> = {
  modified: "수정",
  added: "추가",
  deleted: "삭제",
  untracked: "새 파일",
  conflict: "충돌",
};

/** 목록 줄의 한 글자 표시 */
export const KIND_MARK: Record<GitFileKind, string> = {
  modified: "M",
  added: "A",
  deleted: "D",
  untracked: "U",
  conflict: "!",
};

const HUNK_RE = /^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@ ?(.*)$/;

/** git 통합 diff(파일 하나) → 파일 diff. 줄 번호는 원래 파일 번호 */
export function parseGitDiff(text: string, path: string, label: string): FileDiff {
  let kind: FileKind = "edit";
  const hunks: Hunk[] = [];
  let cur: Hunk | null = null;
  let a = 0;
  let b = 0;
  let added = 0;
  let removed = 0;
  const lines = text.replace(/\r\n/g, "\n").split("\n");
  if (lines.length && lines[lines.length - 1] === "") lines.pop();
  for (const line of lines) {
    if (!cur) {
      if (line.startsWith("new file mode") || line === "--- /dev/null") kind = "add";
      else if (line.startsWith("deleted file mode") || line === "+++ /dev/null") kind = "delete";
    }
    const m = HUNK_RE.exec(line);
    if (m) {
      a = Number(m[1]);
      b = Number(m[3]);
      cur = { head: line, lines: [] };
      hunks.push(cur);
      continue;
    }
    if (!cur) continue;
    const c = line[0];
    let l: DiffLine | null = null;
    if (c === "+") {
      l = { kind: "add", text: line.slice(1), a: null, b: b++ };
      added++;
    } else if (c === "-") {
      l = { kind: "del", text: line.slice(1), a: a++, b: null };
      removed++;
    } else if (c === " " || line === "") {
      l = { kind: "ctx", text: line.slice(1), a: a++, b: b++ };
    }
    // "\ No newline at end of file" 같은 표식은 건너뛴다
    if (l) cur.lines.push(l);
  }
  return { path, moveTo: null, kind, tools: [label], hunks, added, removed };
}

export interface Gate {
  ok: boolean;
  reason: string | null;
}

/** 커밋 단추 — 막히면 그 까닭(실행 중이 먼저) */
export function commitGate(view: GitView | null, picked: ReadonlySet<string>, message: string, running: boolean): Gate {
  if (!view || view.state !== "ok") return { ok: false, reason: "git 상태를 읽은 뒤에 커밋할 수 있습니다" };
  if (view.busy) return { ok: false, reason: view.busy };
  if (view.blocked) return { ok: false, reason: view.blocked };
  if (running) return { ok: false, reason: "커밋하는 중입니다" };
  if (picked.size === 0) return { ok: false, reason: "커밋할 파일을 고르세요(기본은 아무것도 고르지 않습니다)" };
  if (!message.trim()) return { ok: false, reason: "커밋 메시지를 쓰세요" };
  return { ok: true, reason: null };
}

/** 고를 수 있는 파일 */
export function selectable(files: readonly GitFile[]): GitFile[] {
  return files.filter((f) => f.selectable);
}

export function toggle(picked: ReadonlySet<string>, path: string): Set<string> {
  const n = new Set(picked);
  if (n.has(path)) n.delete(path);
  else n.add(path);
  return n;
}

/** 다시 읽은 목록에 없는 고른 것은 뺀다 */
export function keepListed(picked: ReadonlySet<string>, files: readonly GitFile[]): Set<string> {
  const ok = new Set(selectable(files).map((f) => f.path));
  return new Set([...picked].filter((p) => ok.has(p)));
}

/** 확인 창 주의 문구 — 폴더째 · 이미 stage 된 다른 파일 */
export function confirmNotes(view: GitView, picked: ReadonlySet<string>): string[] {
  const out: string[] = [];
  const dirs = view.files.filter((f) => picked.has(f.path) && f.dir);
  if (dirs.length) out.push(`폴더 ${dirs.length}개는 그 안의 (무시되지 않은) 파일이 모두 들어갑니다: ${dirs.map((d) => d.path).join(", ")}`);
  const others = view.files.filter((f) => f.staged && !picked.has(f.path));
  if (others.length) out.push(`이미 stage 된 다른 파일 ${others.length}개는 이번 커밋에 넣지 않고 stage 된 채 둡니다`);
  return out;
}

/** 브랜치 이름 → 워크트리 폴더 이름 제안(한 칸짜리) */
export function folderFromBranch(branch: string): string {
  return branch
    .trim()
    .replace(/[/\\:*?"<>|\s]+/g, "-")
    .replace(/^[-.]+/, "")
    .replace(/-+$/, "")
    .slice(0, 80);
}

/** 폴더 이름 검사(Rust `worktree::check_folder` 와 같은 규칙) — 문제가 있으면 그 문구 */
export function folderProblem(name: string): string | null {
  if (!name) return "폴더 이름을 쓰세요";
  if (name.trim() !== name) return "폴더 이름 앞뒤에 빈칸을 둘 수 없습니다";
  if ([...name].length > 80) return "폴더 이름은 80자까지입니다";
  if (name === "." || name === ".." || name.startsWith("-") || name.startsWith(".")) return "폴더 이름은 `.`·`-` 로 시작할 수 없습니다";
  if (/[\u0000-\u001f\u007f/\\:*?"<>|]/.test(name)) return "폴더 이름에는 경로 구분자나 특수 기호를 쓸 수 없습니다";
  return null;
}

/** 저장소 폴더 이름(경로 끝) */
export function repoName(root: string | null): string {
  if (!root) return "";
  const parts = root.split(/[\\/]/).filter(Boolean);
  return parts[parts.length - 1] ?? root;
}

/** 실패 기록 전문(복사용) */
export function failureText(f: CommitOutcome): string {
  const lines = [
    f.reason ?? "커밋이 실패했습니다",
    `명령: ${f.command ?? "(없음)"}`,
    `종료 코드: ${f.code ?? (f.state === "timeout" ? "시간 제한으로 끊음" : "없음")}`,
  ];
  if (f.staged.length) lines.push(`stage 한 파일: ${f.staged.join(", ")}`);
  if (f.stderr.trim()) lines.push("", "[stderr]", f.stderr.trimEnd());
  if (f.stdout.trim()) lines.push("", "[stdout]", f.stdout.trimEnd());
  return lines.join("\n");
}

// ── 훅 실패 기록(사용자가 닫을 때까지) ──────────────────────────────────────

const failures = new Map<string, CommitOutcome>();

export function rememberFailure(root: string, f: CommitOutcome): void {
  failures.set(root, f);
}

export function failureFor(root: string | null): CommitOutcome | null {
  return root ? (failures.get(root) ?? null) : null;
}

export function dismissFailure(root: string): void {
  failures.delete(root);
}

/**
 * 펼친 칸 다시 읽기(워크트리) — 펼 때마다, 그리고 펼쳐 있는 동안 새로 고침 신호마다 읽는다(접혀 있으면 읽지 않는다).
 * 늦게 온 옛 답은 버린다(새로 고침을 연달아 눌러도 마지막 답만 그린다).
 */
export interface OpenReloader {
  /** `<details>` 를 펴고 접을 때 — 펴면 바로 읽는다 */
  toggle: (open: boolean) => void;
  /** 새로 고침 신호 — 펼쳐 있을 때만 읽는다 */
  refresh: () => void;
}
export function openReloader<T>(fetch: () => Promise<T>, apply: (v: T) => void, fail: (e: unknown) => void): OpenReloader {
  let open = false;
  let seq = 0;
  const run = () => {
    const n = ++seq;
    fetch().then(
      (v) => n === seq && apply(v),
      (e) => n === seq && fail(e),
    );
  };
  return {
    toggle(o) {
      open = o;
      if (o) run();
    },
    refresh() {
      if (open) run();
    },
  };
}

/**
 * 일 상태가 바뀐 뒤 다시 읽은 상태에서 **막힘 표시(`busy`)만** 옮긴다 — 파일 목록·diff 는 건드리지 않는다(깜빡임 없음).
 * 같은 저장소의 정상 상태일 때만, 바뀐 게 없으면 같은 객체를 돌려준다(다시 그리지 않게).
 * 커밋 명령은 실행 직전에 Rust 가 다시 확인하므로 이 표시는 안내일 뿐이다.
 */
export function withBusy(cur: GitView | null, next: GitView): GitView | null {
  if (!cur || cur.state !== "ok" || next.state !== "ok" || cur.root !== next.root) return cur;
  return cur.busy === next.busy ? cur : { ...cur, busy: next.busy };
}

/**
 * 한 번에 하나만 — 도는 중에 다시 부르면 끝난 뒤 **한 번만** 더 돈다(신호가 여러 번 와도 마지막 상태를 놓치지 않고, 겹쳐 돌지 않는다).
 */
export function oneAtATime(run: () => Promise<void>): () => void {
  let busy = false;
  let again = false;
  const go = (): void => {
    if (busy) {
      again = true;
      return;
    }
    busy = true;
    again = false;
    run()
      .catch(() => {})
      .finally(() => {
        busy = false;
        if (again) go();
      });
  };
  return go;
}

export const GIT_TEXT = {
  title: "git",
  button: "git 상태",
  buttonTitle: "이 세션 작업 폴더의 git 상태 · 바뀐 파일 diff · 고른 파일만 로컬 커밋 · 워크트리",
  loading: "git 상태를 읽는 중…",
  cancel: "취소",
  retry: "다시",
  refresh: "새로 고침",
  close: "닫기",
  timeout: "5초 안에 끝나지 않아 멈췄습니다 — 저장소가 크면 그럴 수 있습니다.",
  canceled: "취소했습니다.",
  none: "이 세션의 작업 폴더는 git 저장소가 아닙니다.",
  outside: "작업 폴더가 홈 폴더 밖에 있어 git 을 보지 않습니다.",
  missing: "작업 폴더가 없습니다(지웠거나 옮겼습니다).",
  nogit: "git 이 설치되어 있지 않습니다.",
  clean: "바뀐 파일이 없습니다.",
  truncated: (n: number) => `바뀐 것이 너무 많아 앞 ${n}개만 보입니다.`,
  pickHint: "커밋할 파일을 골라 체크하세요 — 기본은 아무것도 고르지 않습니다.",
  all: "모두 고르기",
  none_: "모두 풀기",
  messagePh: "커밋 메시지",
  commit: "커밋…",
  confirmTitle: "로컬 커밋 확인",
  confirmGo: "커밋",
  confirmBack: "돌아가기",
  confirmScope: "이 저장소에 로컬 커밋만 합니다 — 푸시하지 않습니다. 훅(pre-commit 등)은 그대로 돕니다.",
  done: (oid: string | null, branch: string | null) => `커밋했습니다${oid ? ` ${oid}` : ""}${branch ? ` (${branch})` : ""}`,
  hookTitle: "커밋이 끝나지 않았습니다",
  copy: "전문 복사",
  copied: "복사했습니다",
  undoAsk: (n: number) => `고른 파일 ${n}개를 stage 했습니다. stage 를 되돌릴까요? (작업 폴더의 파일 내용은 그대로입니다)`,
  undo: "stage 되돌리기",
  keep: "그대로 두기",
  undone: "stage 를 커밋 전으로 되돌렸습니다.",
  kept: "stage 된 채 두었습니다.",
  diffPick: "파일을 누르면 diff 가 보입니다.",
  redacted: "시크릿처럼 보이는 값을 화면에서 가렸습니다 — 커밋 전에 편집기에서 확인하세요.",
  binary: "바이너리 파일이라 내용을 보이지 않습니다.",
  diffTruncated: "diff 가 너무 커서 앞부분만 보입니다.",
  listing: (n: number, more: boolean) => `새 폴더 — 안의 파일 ${n}개${more ? " 이상" : ""}`,
  staged: "stage 됨",
  splitNarrow: DIFF_TEXT.splitNarrow,
  worktrees: "워크트리",
  wtBranch: "새 브랜치 이름",
  wtFolder: "폴더 이름",
  wtAdd: "워크트리 만들기",
  wtWhere: (base: string, folder: string) => `만들 곳: ${base}/${folder}`,
  wtFrom: (b: string | null) => `지금 ${b ?? "HEAD"} 에서 새 브랜치를 만듭니다. 지우기는 여기서 하지 않습니다 — 정리 제안만 보입니다.`,
  wtMade: (p: string) => `만들었습니다: ${p}`,
  wtMain: "주 작업 트리",
  wtCurrent: "이 세션",
  wtLocked: "잠김",
};
