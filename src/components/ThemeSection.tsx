import { THEME_LABEL, THEME_PREFS } from "../theme/theme";
import { setThemePref, useThemePref } from "../theme/useTheme";

/** 설정 › 일반 › 화면 테마 — 시스템 따라가기(기본) · 라이트 · 다크. 고르면 바로 바뀌고 이 기기에 남는다 */
export function ThemeSection() {
  const pref = useThemePref();
  return (
    <section className="set">
      <h3>화면 테마</h3>
      <div className="set-row">
        <div className="seg" role="radiogroup" aria-label="화면 테마">
          {THEME_PREFS.map((p) => (
            <button key={p} role="radio" aria-checked={pref === p} className={pref === p ? "on" : ""} onClick={() => setThemePref(p)}>
              {THEME_LABEL[p]}
            </button>
          ))}
        </div>
      </div>
      <p className="set-note">시스템 따라가기는 운영체제의 라이트·다크 설정이 바뀌면 함께 바뀝니다. 이 기기에만 적용됩니다.</p>
    </section>
  );
}
