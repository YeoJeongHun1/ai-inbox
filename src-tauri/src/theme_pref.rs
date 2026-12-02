//! 화면 테마(시스템 따라가기·라이트·다크) — 창의 네이티브 쪽만 맡는다. 색 토큰·화면 전환은 웹 화면(`src/theme/*`)이 한다.
//!
//! 왜 Rust 에도 있나: 첫 그림 전(웹뷰가 칠하기 전)에는 창 바탕색(`backgroundColor`)이 보인다. 다크를 골랐는데 이 바탕이
//! 크림색이면 켤 때마다 밝게 번쩍인다. 그래서 고른 값을 데이터 폴더에 한 줄(`theme-pref`)로 남기고, 창을 만들 때 읽어
//! 창 테마(`theme`)와 바탕색을 정한다. 시스템 따라가기면 창 테마를 비워 두고 만든 직후 실제 테마로 바탕을 고른다.
//! 화면(설정)에서 바꾸면 `theme_pref_set` 이 저장하고 떠 있는 창에도 바로 건다.
//! 폰 RPC 로는 열지 않는다(이 기기의 화면 설정).

use std::path::Path;

use tauri::window::Color;
use tauri::Theme;

/// 고른 테마
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemePref {
    System,
    Light,
    Dark,
}

/// 데이터 폴더 안 파일 이름 — 내용은 `system`·`light`·`dark` 한 낱말
pub const PREF_FILE: &str = "theme-pref";

/// 첫 그림 전 바탕 — 라이트·다크 종이색(src/theme/theme.ts `SCHEME_BG` · tokens.css · theme/dark.css 의 `--paper` 와 같다)
pub const LIGHT_BG: Color = Color(0xff, 0xfd, 0xf6, 0xff);
pub const DARK_BG: Color = Color(0x24, 0x1e, 0x19, 0xff);

impl ThemePref {
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim() {
            "system" => Some(Self::System),
            "light" => Some(Self::Light),
            "dark" => Some(Self::Dark),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    /// 창 테마 — 시스템 따라가기면 비워 둔다(운영체제를 따른다)
    pub fn window_theme(self) -> Option<Theme> {
        match self {
            Self::System => None,
            Self::Light => Some(Theme::Light),
            Self::Dark => Some(Theme::Dark),
        }
    }
}

/// 저장된 값 — 없거나 읽을 수 없거나 모르는 값이면 시스템 따라가기
pub fn read(dir: &Path) -> ThemePref {
    std::fs::read_to_string(dir.join(PREF_FILE)).ok().and_then(|s| ThemePref::parse(&s)).unwrap_or(ThemePref::System)
}

pub fn write(dir: &Path, pref: ThemePref) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("테마 저장 폴더를 만들지 못했습니다: {e}"))?;
    std::fs::write(dir.join(PREF_FILE), pref.as_str()).map_err(|e| format!("테마를 저장하지 못했습니다: {e}"))
}

/// 실제로 그려지는 테마 → 바탕색(시스템 따라가기는 창이 알려 준 테마로)
pub fn bg_for(effective: Theme) -> Color {
    match effective {
        Theme::Dark => DARK_BG,
        _ => LIGHT_BG,
    }
}

/// 고른 값과 창이 알려 준 테마 → 실제 테마(창이 모르면 라이트)
pub fn effective(pref: ThemePref, window: Option<Theme>) -> Theme {
    pref.window_theme().or(window).unwrap_or(Theme::Light)
}

/// 창을 만든 직후(같은 메인 스레드 차례 — 첫 그림 전) 바탕을 실제 테마에 맞춘다
pub fn paint_main_bg(w: &tauri::WebviewWindow, pref: ThemePref) {
    let bg = bg_for(effective(pref, w.theme().ok()));
    if bg != LIGHT_BG {
        let _ = w.set_background_color(Some(bg));
    }
}

/// 설정에서 테마를 고를 때 — 저장하고 떠 있는 메인 창의 테마·바탕에도 바로 건다
#[tauri::command]
pub fn theme_pref_set(app: tauri::AppHandle, pref: String) -> Result<(), String> {
    use tauri::Manager;
    let p = ThemePref::parse(&pref).ok_or_else(|| format!("모르는 테마 값입니다: {pref}"))?;
    write(&crate::paths::data_dir(), p)?;
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.set_theme(p.window_theme());
        let _ = w.set_background_color(Some(bg_for(effective(p, w.theme().ok()))));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("aiinbox-theme-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn parse_and_round_trip() {
        for p in [ThemePref::System, ThemePref::Light, ThemePref::Dark] {
            assert_eq!(ThemePref::parse(p.as_str()), Some(p));
        }
        assert_eq!(ThemePref::parse(" dark\n"), Some(ThemePref::Dark));
        assert_eq!(ThemePref::parse("Dark"), None, "대소문자까지 같아야 한다(화면이 쓰는 값만)");
        assert_eq!(ThemePref::parse(""), None);
    }

    #[test]
    fn read_defaults_to_system_and_write_persists() {
        let d = tmp("rw");
        assert_eq!(read(&d), ThemePref::System, "파일이 없으면 시스템 따라가기");
        write(&d, ThemePref::Dark).unwrap();
        assert_eq!(read(&d), ThemePref::Dark);
        std::fs::write(d.join(PREF_FILE), "purple").unwrap();
        assert_eq!(read(&d), ThemePref::System, "모르는 값은 시스템 따라가기");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn window_theme_and_background() {
        assert_eq!(ThemePref::System.window_theme(), None);
        assert_eq!(ThemePref::Light.window_theme(), Some(Theme::Light));
        assert_eq!(ThemePref::Dark.window_theme(), Some(Theme::Dark));
        // 고른 값이 먼저, 시스템 따라가기면 창이 알려 준 테마, 모르면 라이트
        assert_eq!(effective(ThemePref::Light, Some(Theme::Dark)), Theme::Light);
        assert_eq!(effective(ThemePref::Dark, Some(Theme::Light)), Theme::Dark);
        assert_eq!(effective(ThemePref::System, Some(Theme::Dark)), Theme::Dark);
        assert_eq!(effective(ThemePref::System, None), Theme::Light);
        assert_eq!(bg_for(Theme::Dark), DARK_BG);
        assert_eq!(bg_for(Theme::Light), LIGHT_BG);
    }

    /// 바탕색이 화면 쪽 값(theme.ts·boot 스크립트·토큰)과 같다 — 첫 그림 전후 색이 같아야 번쩍임이 없다
    #[test]
    fn background_matches_screen_tokens() {
        let hex = |c: Color| format!("#{:02x}{:02x}{:02x}", c.0, c.1, c.2);
        let ts = include_str!("../../src/theme/theme.ts");
        let boot = include_str!("../../public/theme-boot.js");
        let dark_css = include_str!("../../src/theme/dark.css");
        let tokens = include_str!("../../src/tokens.css");
        let (l, d) = (hex(LIGHT_BG), hex(DARK_BG));
        assert!(ts.contains(&format!("light: \"{l}\"")) && ts.contains(&format!("dark: \"{d}\"")));
        assert!(boot.contains(&format!("light: \"{l}\"")) && boot.contains(&format!("dark: \"{d}\"")));
        assert!(tokens.contains(&format!("--paper: {l};")));
        assert!(dark_css.contains(&format!("--paper: {d};")));
    }
}
