/**
 * 화면 테마 걸기 — 판정은 `theme.ts`(순수). 첫 그림 전에는 `public/theme-boot.js` 가 같은 일을 이미 해 두고,
 * 여기서는 (1) 시스템 따라가기일 때 시스템 테마가 바뀌면 다시 걸고 (2) 설정에서 고르면 저장하고 바로 건다.
 * 창 바탕(네이티브)은 Rust `theme_pref_set` 이 맞춘다 — 다음 실행의 첫 그림 전 바탕도 이 값으로 정해진다(실패해도 화면은 그대로 바뀐다).
 */
import { useSyncExternalStore } from "react";
import { invoke } from "@tauri-apps/api/core";
import { quiet } from "../quiet";
import { parsePref, resolveScheme, SCHEME_BG, THEME_STORAGE_KEY, type Scheme, type ThemePref } from "./theme";

const DARK_QUERY = "(prefers-color-scheme: dark)";

function readPref(): ThemePref {
  try {
    return parsePref(window.localStorage.getItem(THEME_STORAGE_KEY));
  } catch {
    return "system";
  }
}

function systemDark(): boolean {
  try {
    return window.matchMedia(DARK_QUERY).matches;
  } catch {
    return false;
  }
}

/** `<html>` 에 고른 값·그릴 값·첫 그림 바탕을 건다(theme-boot.js 와 같은 일) */
export function applyScheme(pref: ThemePref): Scheme {
  const scheme = resolveScheme(pref, systemDark());
  const root = document.documentElement;
  root.setAttribute("data-theme", pref);
  root.setAttribute("data-scheme", scheme);
  root.style.background = SCHEME_BG[scheme];
  root.style.colorScheme = scheme;
  return scheme;
}

let current: ThemePref = "system";
const subs = new Set<() => void>();

/** 앱 시작 때 한 번 — 지금 값을 다시 걸고 시스템 테마 바뀜을 듣는다 */
export function startTheme(): void {
  current = readPref();
  applyScheme(current);
  try {
    window.matchMedia(DARK_QUERY).addEventListener("change", () => {
      if (current === "system") applyScheme(current);
    });
  } catch {
    /* matchMedia 가 없는 환경(시험) */
  }
}

/** 설정에서 고를 때 — 저장 · 바로 걸기 · 창 바탕(Rust) 알리기 */
export function setThemePref(pref: ThemePref): void {
  current = pref;
  try {
    window.localStorage.setItem(THEME_STORAGE_KEY, pref);
  } catch {
    /* 저장소를 못 쓰면 이번 실행에만 */
  }
  applyScheme(pref);
  subs.forEach((f) => f());
  void invoke("theme_pref_set", { pref }).catch(quiet("테마 창 바탕"));
}

export function useThemePref(): ThemePref {
  return useSyncExternalStore(
    (f) => {
      subs.add(f);
      return () => subs.delete(f);
    },
    () => current,
    () => "system",
  );
}
