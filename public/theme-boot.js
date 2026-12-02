// 첫 그림 전 테마 걸기 — 스크립트 묶음(React)이 뜨기 전에 <html data-theme·data-scheme> 와 바탕색을 맞춰 다크에서도 밝은 번쩍임이 없게.
// 인라인 스크립트는 CSP(script-src 'self')에 막히니 같은 출처의 파일로 둔다. 값·키는 src/theme/theme.ts 와 같다(시험이 대조).
(function () {
  var KEY = "conoti.theme";
  var BG = { light: "#fffdf6", dark: "#241e19" };
  var pref = "system";
  try {
    var v = window.localStorage.getItem(KEY);
    if (v === "light" || v === "dark" || v === "system") pref = v;
  } catch (e) {
    /* 저장소를 못 읽으면 시스템 따라가기 */
  }
  var dark = false;
  try {
    dark = window.matchMedia("(prefers-color-scheme: dark)").matches;
  } catch (e) {
    /* 모르면 라이트 */
  }
  var scheme = pref === "system" ? (dark ? "dark" : "light") : pref;
  var root = document.documentElement;
  root.setAttribute("data-theme", pref);
  root.setAttribute("data-scheme", scheme);
  root.style.background = BG[scheme];
  root.style.colorScheme = scheme;
})();
