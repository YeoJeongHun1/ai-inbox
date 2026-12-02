/**
 * 화면 테마 — 순수 함수(DOM 없음). 붙이는 쪽은 `useTheme.ts`, 첫 그림 전은 `public/theme-boot.js`(같은 키·같은 바탕색을 쓴다 · 시험이 대조).
 *  - 고르는 값(`ThemePref`): 시스템 따라가기(기본) · 라이트 · 다크. 이 기기의 화면 설정이라 웹뷰 저장소(`THEME_STORAGE_KEY`)에 둔다.
 *    창 바탕(첫 그림 전 네이티브 바탕)도 맞추려고 Rust(`theme_pref_set`)에도 알려 데이터 폴더에 한 줄로 남긴다.
 *  - 실제로 그리는 값(`Scheme`): 라이트 · 다크. `<html data-scheme>` 으로 걸고 색 토큰은 tokens.css(라이트)·theme/dark.css(다크).
 */

export type ThemePref = "system" | "light" | "dark";
export type Scheme = "light" | "dark";

export const THEME_PREFS: readonly ThemePref[] = ["system", "light", "dark"];
export const THEME_STORAGE_KEY = "conoti.theme";
/** 첫 그림 전 바탕 — 각 테마의 종이색(tokens.css·theme/dark.css 의 --paper 와 같아야 한다 · 시험이 대조) */
export const SCHEME_BG: Readonly<Record<Scheme, string>> = { light: "#fffdf6", dark: "#241e19" };

export const THEME_LABEL: Readonly<Record<ThemePref, string>> = { system: "시스템 따라가기", light: "라이트", dark: "다크" };

/** 저장된 글 → 고르는 값(없거나 모르는 값은 시스템 따라가기) */
export function parsePref(v: string | null | undefined): ThemePref {
  return v === "light" || v === "dark" || v === "system" ? v : "system";
}

/** 고른 값 + 시스템이 다크인지 → 그릴 값 */
export function resolveScheme(pref: ThemePref, systemDark: boolean): Scheme {
  if (pref === "light" || pref === "dark") return pref;
  return systemDark ? "dark" : "light";
}

// ── 색 대비(WCAG 2.x) — 시험이 토큰 쌍을 계산하는 데 쓴다 ─────────────────────

/** '#rgb'·'#rrggbb' → [r,g,b] 0~255 (그 밖의 꼴은 null) */
export function parseHex(hex: string): [number, number, number] | null {
  const m = /^#([0-9a-f]{3}|[0-9a-f]{6})$/i.exec(hex.trim());
  if (!m) return null;
  const h = m[1].length === 3 ? [...m[1]].map((c) => c + c).join("") : m[1];
  return [0, 2, 4].map((i) => parseInt(h.slice(i, i + 2), 16)) as [number, number, number];
}

/** 상대 휘도(sRGB) */
export function luminance([r, g, b]: [number, number, number]): number {
  const f = (c: number) => {
    const s = c / 255;
    return s <= 0.04045 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
  };
  return 0.2126 * f(r) + 0.7152 * f(g) + 0.0722 * f(b);
}

/** 두 색의 대비(1~21) — 해석할 수 없는 색이면 NaN */
export function contrastRatio(a: string, b: string): number {
  const x = parseHex(a);
  const y = parseHex(b);
  if (!x || !y) return NaN;
  const [hi, lo] = [luminance(x), luminance(y)].sort((p, q) => q - p);
  return (hi + 0.05) / (lo + 0.05);
}
