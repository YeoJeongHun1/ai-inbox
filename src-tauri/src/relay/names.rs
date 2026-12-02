//! 기기·환경 이름 표준화 — 허용 창·기기 목록·승인 화면·보안 알림이 모두 이 규칙으로 그린다(docs/RELAY.md §7-5).
//!
//! 이름은 기기(또는 서버)가 스스로 알리는 값이라 믿지 않는다. 방향 바꾸기(U+202E)·영폭 문자(U+200B)·격리 문자(U+2066)로
//! "철수의 폰"처럼 보이게 꾸미거나, 보이지 않는 글자만으로 빈 이름을 만들어 다른 기기와 헷갈리게 하는 것을 막는다.
//!
//! 순서(서버·PC·앱·웹 같은 규칙): NFKC → 지우기(범주 Cc·Cf·Cs·Co·Cn·Zl·Zp + 보이지 않는 글자 목록) → Zs 는 공백 하나로 →
//! 앞뒤 공백 제거 → **코드포인트 40개**로 자름 → 다시 앞뒤 공백 제거 → 남은 것이 없거나 전부 결합 부호(Mn·Mc·Me)·공백이면 "이름 없는 기기".
//! 비슷하게 생긴 다른 글자(호모글리프)는 남는다 — 그래서 화면은 이름 옆에 늘 종류 아이콘과 출처를 같이 그린다.

use icu_normalizer::ComposingNormalizerBorrowed;
use icu_properties::props::GeneralCategory;
use icu_properties::CodePointMapData;

/// 표준화한 이름의 최대 길이(유니코드 코드포인트 수 — UTF-16 단위·글자 묶음 단위가 아님)
pub const MAX_CHARS: usize = 40;
/// 지우고 나니 보이는 글자가 없을 때
pub const UNNAMED: &str = "이름 없는 기기";
/// 들어온 값에서 볼 최대 코드포인트 수 — **DoS 방지용 바깥 상한일 뿐**(R14 결과를 바꾸지 않을 만큼 크게). 표준화는 이 안에서 끝까지 하고
/// 그 **뒤에** 40자로 자른다(400 에서 먼저 자르면 영폭 문자 400개 뒤의 이름이 사라져 서버·앱과 결과가 달라졌다).
/// 정규화는 글자를 하나씩 흘려 보내며(NFKC 는 글자 수를 몇 배로 늘릴 수 있다) 결과가 40자가 되면 멈춘다
const RAW_LIMIT: usize = 4_000;

/// 범주로는 걸리지 않지만 화면에 아무것도 그리지 않는 글자 — 한글 채움 문자 · 점자 빈칸 · 결합 무시 · 크메르 모음 ·
/// 몽골 자유 변형 선택자 · 변형 선택자
fn invisible(c: char) -> bool {
    matches!(c,
        '\u{115F}' | '\u{1160}' | '\u{3164}' | '\u{FFA0}' | '\u{2800}' | '\u{034F}' | '\u{17B4}' | '\u{17B5}'
        | '\u{180B}'..='\u{180F}' | '\u{FE00}'..='\u{FE0F}' | '\u{E0100}'..='\u{E01EF}')
}

fn category(c: char) -> GeneralCategory {
    CodePointMapData::<GeneralCategory>::new().get(c)
}

fn dropped(c: char) -> bool {
    matches!(
        category(c),
        GeneralCategory::Control
            | GeneralCategory::Format
            | GeneralCategory::Surrogate
            | GeneralCategory::PrivateUse
            | GeneralCategory::Unassigned
            | GeneralCategory::LineSeparator
            | GeneralCategory::ParagraphSeparator
    ) || invisible(c)
}

/// 혼자서는 보이는 글자가 아닌 것(결합 부호·공백)
fn not_visible_alone(c: char) -> bool {
    matches!(
        category(c),
        GeneralCategory::NonspacingMark | GeneralCategory::SpacingMark | GeneralCategory::EnclosingMark | GeneralCategory::SpaceSeparator
    )
}

/// 이름을 표준화한다. 결과는 늘 1~40 코드포인트이고 제어·서식·보이지 않는 글자가 없다.
pub fn standardize(raw: &str) -> String {
    // NFKC → 지우기 → Zs 는 공백 하나 → 앞 공백 없음(뒤 공백은 다음 글자가 와야 붙는다) — 흘려 보내며 결과 40자에서 멈춘다.
    // 정규화 반복자는 결합을 다 본 뒤에 글자를 내놓으므로 앞 40자는 끝까지 정규화한 결과의 앞 40자와 같다
    let nfkc = ComposingNormalizerBorrowed::new_nfkc().normalize_iter(raw.chars().take(RAW_LIMIT));
    let mut out = String::new();
    let mut n = 0usize;
    let mut space = false;
    for c in nfkc {
        if dropped(c) {
            continue;
        }
        if category(c) == GeneralCategory::SpaceSeparator {
            space = true;
            continue;
        }
        if space && n > 0 {
            out.push(' ');
            n += 1;
        }
        space = false;
        if n >= MAX_CHARS {
            break;
        }
        out.push(c);
        n += 1;
        if n >= MAX_CHARS {
            break;
        }
    }
    let cut: String = out.chars().take(MAX_CHARS).collect();
    let cut = cut.trim();
    if cut.chars().all(not_visible_alone) {
        UNNAMED.to_string()
    } else {
        cut.to_string()
    }
}

/// 이름에 표준화가 지운 글자가 있었나(허용 창에 "이름에 보이지 않는 글자가 있어 지웠어요"를 띄울 때 — 연결 스레드가 부른다)
#[cfg_attr(not(test), allow(dead_code))]
pub fn was_altered(raw: &str) -> bool {
    let std = standardize(raw);
    let plain: String = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    std != plain
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_names_stay() {
        assert_eq!(standardize("철수의 iPhone 15"), "철수의 iPhone 15");
        assert_eq!(standardize("  Galaxy   S24  "), "Galaxy S24");
        assert_eq!(standardize("  iPhone\u{0}\n 15 "), "iPhone 15");
        assert_eq!(standardize("❤️ 집 PC"), "❤ 집 PC", "변형 선택자(기본 무시 문자)는 지운다 — 글자는 남는다");
    }

    #[test]
    fn direction_and_zero_width_tricks_are_removed() {
        // "철수의 폰" 처럼 보이게 뒤집기 · 영폭 · 격리 · 결합 무시 · BOM · 소프트 하이픈
        for (raw, want) in [
            ("\u{202E}폰 의수철", "폰 의수철"),
            ("철\u{200B}수\u{200C}의\u{200D} 폰", "철수의 폰"),
            ("\u{2066}철수의 폰\u{2069}", "철수의 폰"),
            ("\u{2067}abc\u{2068}d\u{202A}e\u{202B}f\u{202C}g\u{202D}", "abcdefg"),
            ("\u{FEFF}철수\u{00AD}의 폰", "철수의 폰"),
            ("철수의\u{2028}폰\u{2029}", "철수의폰"),
            ("철수\u{E000}\u{F8FF}의 폰", "철수의 폰"),
            ("철수\u{0378}의 폰", "철수의 폰"), // 미할당(Cn)
            ("철\u{034F}수\u{17B4}\u{17B5}의 폰", "철수의 폰"),
            ("\u{180E}철수\u{2060}\u{2061}\u{2062}\u{2063}\u{2064}의 폰", "철수의 폰"),
        ] {
            assert_eq!(standardize(raw), want, "{raw:?}");
        }
    }

    #[test]
    fn invisible_only_names_become_unnamed() {
        for raw in [
            "",
            "   ",
            "\u{200B}\u{200B}",
            "\u{3164}\u{3164}",       // 한글 채움 문자(NFKC 뒤 Lo)
            "\u{FFA0}",               // 반각 한글 채움
            "\u{115F}\u{1160}",       // 초성·중성 채움
            "\u{2800}\u{2800}\u{2800}", // 점자 빈칸(So)
            "\u{034F}\u{17B4}",       // 결합 무시·크메르 모음(Mn)
            "\u{202E}\u{2066}\u{FEFF}",
            "\u{3000}\u{3000}",       // 전각 공백 → 공백 → 비움
            "\t\n\r",
            "\u{180B}\u{180C}\u{180D}\u{180F}", // 몽골 자유 변형 선택자
            "\u{FE0F}\u{E0100}\u{E01EF}",       // 변형 선택자
            "\u{0301}\u{0308}",       // 결합 부호만(Mn) — 혼자서는 보이는 글자가 아님
            "\u{0903}\u{20DD}",       // Mc · Me
            " \u{0301} \u{00A0}",     // 공백·결합 부호 섞음
        ] {
            assert_eq!(standardize(raw), UNNAMED, "{raw:?}");
        }
        // 보이지 않는 글자로 띄어 쓴 척하기 — 공백으로 바뀌지 않고 사라진다
        assert_eq!(standardize("철수\u{3164}폰"), "철수폰");
        assert_eq!(standardize("철수\u{2800}폰"), "철수폰");
    }

    #[test]
    fn nfkc_folds_lookalike_forms() {
        assert_eq!(standardize("ＡＢＣ　폰"), "ABC 폰", "전각 영문·공백");
        assert_eq!(standardize("ﬁle"), "file", "합자");
        assert_eq!(standardize("Ⅻ"), "XII");
    }

    #[test]
    fn length_is_40_code_points_after_cleaning() {
        let long = "가".repeat(100);
        assert_eq!(standardize(&long).chars().count(), MAX_CHARS);
        // 이모지 40개 — UTF-16 으로는 80 단위지만 코드포인트로 센다
        let emoji = "😀".repeat(50);
        assert_eq!(standardize(&emoji).chars().count(), MAX_CHARS);
        // 자른 끝의 공백은 다시 지운다
        let edge = format!("{} 끝", "a".repeat(39));
        assert_eq!(standardize(&edge), "a".repeat(39));
        // 숨은 글자로 40자를 채워 뒤의 글자를 밀어내지 못한다(지운 뒤에 센다)
        let padded = format!("{}보이는이름", "\u{200B}".repeat(60));
        assert_eq!(standardize(&padded), "보이는이름");
        // 아주 긴 입력도 빨리 끝난다
        let huge = "\u{FDFA}".repeat(100_000); // NFKC 로 18자씩 늘어나는 글자
        assert!(standardize(&huge).chars().count() <= MAX_CHARS);
    }

    /// 끝까지 정규화한 뒤 자르는 기준 구현(R14 그대로 — 바깥 상한 없음)
    fn reference(raw: &str) -> String {
        let nfkc = ComposingNormalizerBorrowed::new_nfkc().normalize(raw);
        let mut out = String::new();
        let mut space = false;
        for c in nfkc.chars() {
            if dropped(c) {
                continue;
            }
            if category(c) == GeneralCategory::SpaceSeparator {
                space = true;
                continue;
            }
            if space && !out.is_empty() {
                out.push(' ');
            }
            space = false;
            out.push(c);
        }
        let cut: String = out.chars().take(MAX_CHARS).collect();
        let cut = cut.trim();
        if cut.chars().all(not_visible_alone) {
            UNNAMED.to_string()
        } else {
            cut.to_string()
        }
    }

    /// 리뷰 지적(탐침 D): 지우기·정규화 **뒤에** 40자로 자른다 — 보이지 않는 글자가 400개 넘게 앞에 있어도 뒤의 이름이 남는다(서버·앱과 같은 결과).
    /// 흘려 보내며 40자에서 멈춰도 끝까지 정규화한 결과와 같다(결합·재배열·늘어나는 글자가 40자 경계에 걸쳐도)
    #[test]
    fn cut_happens_after_cleaning_not_before() {
        for n in [399, 400, 401, 1_000, 3_990] {
            let raw = format!("{}보이는이름", "\u{200B}".repeat(n));
            assert_eq!(standardize(&raw), "보이는이름", "영폭 문자 {n}개 뒤");
            assert_eq!(standardize(&raw), reference(&raw));
        }
        let a39 = "a".repeat(39);
        for raw in [
            format!("{a39}e\u{0301}b"),             // 결합(é) 이 40번째
            format!("{a39}e\u{0301}\u{0327}"),      // 재배열이 필요한 결합 부호
            format!("{a39}\u{1100}\u{1161}\u{11A8}"), // 한글 자모 결합(각)
            format!("{a39} b"),                     // 40번째가 공백 → 다시 앞뒤 공백 제거
            format!("{a39}\u{200B} \u{3000}y"),
            format!("\u{FDFA}{}", "x".repeat(50)),   // NFKC 로 18자가 되는 글자
            format!("{}  나다", "가".repeat(38)),
            format!("{}\u{0301}끝", "\u{200B}".repeat(500)),
            "ＡＢＣ　폰".repeat(10),
            "😀".repeat(45),
        ] {
            assert_eq!(standardize(&raw), reference(&raw), "{raw:?}");
        }
        // 4,000 코드포인트는 DoS 방지용 바깥 상한 — 그 밖은 보지 않는다(이름 없는 기기로, 안전 쪽)
        assert_eq!(standardize(&format!("{}이름", "\u{200B}".repeat(4_000))), UNNAMED);
    }

    #[test]
    fn altered_flag() {
        assert!(!was_altered("철수의 폰"));
        assert!(was_altered("\u{202E}철수의 폰"));
    }
}
