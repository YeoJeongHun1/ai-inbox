// 사이드바 "프로젝트별" 묶음 — 화면에서만 다시 나눈다. 서버 목록·순서·폰 `session_list` 는 그대로다(이 모듈은 앱 명령을 부르지 않는다).
// 기본은 지금의 시간 묶음(listGroups.ts). 토글 값은 이 PC 의 화면 설정(localStorage)에만 둔다.
import { GROUP_LABEL } from "./listGroups.ts";

export type GroupMode = "time" | "project";
export const GROUP_MODE_KEY = "conoti.sidebar.group";

export function loadGroupMode(): GroupMode {
  try {
    return localStorage.getItem(GROUP_MODE_KEY) === "project" ? "project" : "time";
  } catch {
    return "time"; // 저장소를 못 읽으면 기본(시간 묶음)
  }
}

export function saveGroupMode(m: GroupMode): void {
  try {
    localStorage.setItem(GROUP_MODE_KEY, m);
  } catch {
    /* 저장 못 해도 이번 창에서는 그대로 */
  }
}

interface ProjectItem {
  pinned: boolean;
  must?: number;
  project_dir: string | null;
  project_name: string | null;
}

/** 같은 저장소의 워크트리(`<저장소>/.claude/worktrees/<이름>` · `<저장소>/.worktrees/<이름>`)는 저장소 묶음으로 — 그 밖의 위치는 폴더 그대로 */
export function projectRoot(dir: string): string {
  const d = dir.replace(/\\/g, "/").replace(/\/+$/, "");
  for (const mark of ["/.claude/worktrees/", "/.worktrees/"]) {
    const i = d.indexOf(mark);
    if (i > 0) return d.slice(0, i);
  }
  return d;
}

/** 묶음 열쇠·이름 — 폴더를 모르면 "폴더 모름" 하나로 */
export function projectOf(s: ProjectItem): { key: string; label: string } {
  if (!s.project_dir) return { key: "", label: "폴더 모름" };
  const root = projectRoot(s.project_dir);
  const base = root.split("/").filter(Boolean).pop() ?? root;
  // 워크트리면 저장소 폴더 이름, 아니면 세션이 알려 준 프로젝트 이름(없으면 폴더 끝 이름)
  const label = root !== s.project_dir.replace(/\\/g, "/").replace(/\/+$/, "") ? base : s.project_name || base;
  return { key: root, label };
}

export interface Group<T> {
  key: string;
  label: string;
  /** 머리에 마우스를 올리면 보일 전체 경로 */
  title?: string;
  items: T[];
}

/** 프로젝트별 묶음 — 반드시 답할 것·고정은 지금처럼 맨 위 묶음, 나머지는 프로젝트별(가장 최근 활동이 있는 프로젝트 먼저 —
 *  서버 순서가 최근 순이므로 처음 나온 순서). 묶음 안 순서도 서버 순서 그대로. 같은 이름의 다른 폴더는 이름 뒤에 상위 폴더를 붙여 가른다 */
export function groupByProject<T extends ProjectItem>(list: readonly T[]): Group<T>[] {
  const must: T[] = [];
  const pinned: T[] = [];
  const by = new Map<string, Group<T>>();
  for (const s of list) {
    if ((s.must ?? 0) > 0) {
      must.push(s);
      continue;
    }
    if (s.pinned) {
      pinned.push(s);
      continue;
    }
    const { key, label } = projectOf(s);
    const g = by.get(key);
    if (g) g.items.push(s);
    else by.set(key, { key: `p:${key}`, label, title: key || undefined, items: [s] });
  }
  const projects = [...by.values()];
  // 같은 이름이 둘 이상이면 상위 폴더 이름을 붙인다(…/a/app · …/b/app → "app · a", "app · b")
  const seen = new Map<string, number>();
  for (const g of projects) seen.set(g.label, (seen.get(g.label) ?? 0) + 1);
  for (const g of projects) {
    if ((seen.get(g.label) ?? 0) > 1 && g.title) {
      const parts = g.title.split("/").filter(Boolean);
      if (parts.length > 1) g.label = `${g.label} · ${parts[parts.length - 2]}`;
    }
  }
  const out: Group<T>[] = [];
  if (must.length) out.push({ key: "must", label: GROUP_LABEL.must, items: must });
  if (pinned.length) out.push({ key: "pinned", label: GROUP_LABEL.pinned, items: pinned });
  return out.concat(projects);
}
