//! 말한 세션 이름 해석 — 코노티 폰의 음성 세션 전환 매처(`voice_name_match.dart`)를 Rust 로 옮긴 것(세션 판만, PC 이름 판 없음).
//!
//! 쓰는 곳: 세션 스킬 CLI(`session_cli.rs`)의 `focus`·`resolve`. 받아쓰기로 온 말("알파 영이로", "alpha two")을 그대로 받아도 대상을 찾되,
//! **정확 일치만 옮기고** 퍼지 일치 하나는 `Confirm`(되묻기), 후보 여럿은 `Ambiguous`, 없으면 `NotFound` 다(폰과 같은 규칙).
//!
//! 정규화: NFKC 근사(전각 ASCII·전각 공백) → 소문자 → 기호 제거 → 마지막 토큰의 조사·접미사 한 번 떼기(말한 말에서만) →
//! 이름 뒤에 이어진 숫자 말(ko·en·ja)을 숫자로 → `key0`(공백·`-`·`_`·`.` 제거, 숫자 앞 0 제거) → 한글 로마자(음절 단위) → `key1`(발음 키).
//! 조사와 숫자 말이 겹치면("영일이") 조사를 뗀 해석과 안 뗀 해석을 둘 다 만들어 실제 이름과 맞는 쪽을 쓴다.
//! 점수·문턱은 폰 값과 같다 — 바꾸면 폰 시험(`voice_name_match_test.dart`)과 이 파일의 시험 표를 같이 고친다.

use std::collections::HashSet;

pub const SCORE_EXACT: f64 = 1.00;
pub const SCORE_KEY1: f64 = 0.93;
pub const SCORE_PREFIX: f64 = 0.85;
/// 이름 안에 들어 있지만 토큰 경계에서 시작하지 않는다("rapid" 안의 "api")
pub const SCORE_INSIDE: f64 = 0.72;
pub const SCORE_FIELD_EQ: f64 = 0.80;
pub const SCORE_FIELD_IN: f64 = 0.70;
pub const JW_FLOOR: f64 = 0.88;
/// 퍼지 일치 최고가 이 이상이고 2위와 [`CONFIRM_GAP`] 이상 떨어지면 그 하나를 되묻는다
pub const CONFIRM_MIN: f64 = 0.85;
pub const CONFIRM_GAP: f64 = 0.08;
/// 이 이상인 후보만 후보로 본다(그 밖 → 없음)
pub const CANDIDATE_MIN: f64 = 0.60;
/// 되묻기·비슷한 이름은 최대 3개
pub const MAX_CANDIDATES: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// 이름(`key0`)이 정확히 같다 — 옮긴다
    Exact,
    /// 퍼지 일치 하나 — "○○ 말씀이세요?" 되묻기(옮기지 않는다)
    Confirm,
    /// 후보 여럿 — 되묻기(옮기지 않는다)
    Ambiguous,
    /// 없다 — 비슷한 이름을 알려 주고 되묻기
    NotFound,
}

/// 비교 대상 하나. `idx` 는 부른 쪽이 돌려받을 번호
#[derive(Clone, Debug, Default)]
pub struct Entry {
    pub idx: usize,
    pub name: String,
    /// 작업 폴더(끝 폴더 이름만 비교에 쓴다)
    pub dir: Option<String>,
    pub named: bool,
    /// 마지막 활동(ms) — 한 시간 안이면 퍼지 점수에 조금 더한다
    pub last_ms: Option<i64>,
}

#[derive(Clone, Debug)]
pub struct Scored {
    pub idx: usize,
    pub name: String,
    pub score: f64,
}

#[derive(Clone, Debug)]
pub struct Resolved {
    pub kind: Kind,
    /// Exact·Confirm 의 대상
    pub pick: Option<Scored>,
    /// Ambiguous 후보(점수 순, 최대 3)
    pub candidates: Vec<Scored>,
    /// NotFound 일 때 비슷한 이름(최대 3)
    pub similar: Vec<String>,
}

impl Resolved {
    fn of(kind: Kind) -> Resolved {
        Resolved { kind, pick: None, candidates: Vec::new(), similar: Vec::new() }
    }
    #[cfg(test)]
    pub fn moves(&self) -> bool {
        self.kind == Kind::Exact
    }
}

// ── 정규화 ────────────────────────────────────────────────────────────

/// NFKC 근사 — 전각 ASCII(！~～)·전각 공백만 반각으로(폰과 같은 판)
pub fn nfkc_lite(s: &str) -> String {
    s.chars()
        .map(|c| {
            let r = c as u32;
            if (0xFF01..=0xFF5E).contains(&r) {
                char::from_u32(r - 0xFEE0).unwrap_or(c)
            } else if r == 0x3000 {
                ' '
            } else {
                c
            }
        })
        .collect()
}

fn keep_char(c: char) -> bool {
    c.is_alphanumeric() || c.is_whitespace() || matches!(c, '-' | '_' | '.')
}

/// 앞뒤 정리 — NFKC 근사 → 소문자 → 이모지·기호 제거 → 공백 하나로
pub fn clean_text(s: &str) -> String {
    let lowered = nfkc_lite(s).to_lowercase();
    let replaced: String = lowered.chars().map(|c| if keep_char(c) { c } else { ' ' }).collect();
    replaced.split_whitespace().collect::<Vec<_>>().join(" ")
}

const KO_PARTICLES: [&str; 16] = ["으로", "에서", "이랑", "하고", "한테", "이", "가", "은", "는", "을", "를", "로", "에", "의", "랑", "께"];
const KO_SUFFIXES: [&str; 8] = ["번째", "세션", "쪽", "거", "것", "꺼", "걸", "번"];
const OTHER_SUFFIXES: [&str; 2] = ["session", "セッション"];

fn sino(c: char) -> Option<&'static str> {
    Some(match c {
        '영' | '공' => "0",
        '일' => "1",
        '이' => "2",
        '삼' => "3",
        '사' => "4",
        '오' => "5",
        '육' | '륙' => "6",
        '칠' => "7",
        '팔' => "8",
        '구' => "9",
        '십' => "10",
        _ => return None,
    })
}

fn word_number(t: &str) -> Option<&'static str> {
    Some(match t {
        "하나" => "1",
        "둘" => "2",
        "셋" => "3",
        "넷" => "4",
        "다섯" => "5",
        "zero" | "oh" => "0",
        "one" => "1",
        "two" => "2",
        "three" => "3",
        "four" => "4",
        "five" => "5",
        "six" => "6",
        "seven" => "7",
        "eight" => "8",
        "nine" => "9",
        "ten" => "10",
        "ゼロ" | "れい" | "〇" => "0",
        "いち" | "一" => "1",
        "に" | "二" => "2",
        "さん" | "三" => "3",
        "よん" | "四" => "4",
        "ご" | "五" => "5",
        "ろく" | "六" => "6",
        "なな" | "七" => "7",
        "はち" | "八" => "8",
        "きゅう" | "九" => "9",
        "じゅう" | "十" => "10",
        _ => return None,
    })
}

/// 숫자 말 토큰 → 숫자 문자열. 숫자 말이 아니면 None
fn number_word(token: &str) -> Option<String> {
    if token.is_empty() {
        return None;
    }
    if token.chars().all(|c| c.is_ascii_digit()) {
        return Some(token.to_string());
    }
    if let Some(w) = word_number(token) {
        return Some(w.to_string());
    }
    let mut out = String::new();
    for c in token.chars() {
        out.push_str(sino(c)?);
    }
    Some(out)
}

fn char_len(s: &str) -> usize {
    s.chars().count()
}

/// 끝에서 `suffix` 를 뗀 앞부분(글자 단위 — 뗀 뒤가 비면 None)
fn strip_end<'a>(s: &'a str, suffix: &str) -> Option<&'a str> {
    if char_len(s) > char_len(suffix) {
        s.strip_suffix(suffix)
    } else {
        None
    }
}

/// 마지막 토큰에서 떼어 낸 변형들(말한 말에서만) — 조사를 뗀 것과 안 뗀 것 둘 다
fn last_token_variants(tokens: &[String]) -> Vec<Vec<String>> {
    let Some((last, head)) = tokens.split_last() else { return vec![vec![]] };
    let mut lasts: Vec<String> = vec![last.clone()];
    for p in KO_PARTICLES {
        if let Some(rest) = strip_end(last, p) {
            if !lasts.iter().any(|l| l == rest) {
                lasts.push(rest.to_string());
            }
            break;
        }
    }
    let mut out = Vec::new();
    for l in lasts {
        let mut handled = false;
        for s in KO_SUFFIXES.iter().chain(OTHER_SUFFIXES.iter()) {
            if l == *s {
                out.push(if head.is_empty() { vec![l.clone()] } else { head.to_vec() });
                handled = true;
                break;
            }
            if let Some(rest) = strip_end(&l, s) {
                let mut a = head.to_vec();
                a.push(rest.to_string());
                out.push(a);
                let mut b = head.to_vec();
                b.push(l.clone());
                out.push(b);
                handled = true;
                break;
            }
        }
        if !handled {
            let mut a = head.to_vec();
            a.push(l);
            out.push(a);
        }
    }
    out
}

/// 숫자 말 바꾸기(이름 토큰 뒤에 이어질 때만). 원래 토큰 해석도 남기고, 영어 `one`·단독 `이` 는 가리키는 말로 버리는 해석도 둔다
fn number_variants(tokens: &[String]) -> Vec<Vec<String>> {
    let mut outs: Vec<Vec<String>> = vec![vec![]];
    for (i, tok) in tokens.iter().enumerate() {
        let num = if i == 0 { None } else { number_word(tok) };
        let mut next = Vec::new();
        for o in &outs {
            match &num {
                Some(n) if n != tok => {
                    let mut a = o.clone();
                    a.push(n.clone());
                    next.push(a);
                    let mut b = o.clone();
                    b.push(tok.clone());
                    next.push(b);
                    if tok == "one" || tok == "이" {
                        next.push(o.clone());
                    }
                }
                _ => {
                    let mut a = o.clone();
                    a.push(tok.clone());
                    next.push(a);
                }
            }
        }
        outs = next;
        outs.truncate(16);
    }
    outs
}

/// 공백·구분자 제거 + 숫자 앞 0 제거(`dana02` ≡ `dana2`)
pub fn key0(s: &str) -> String {
    let dropped: Vec<char> = s.chars().filter(|c| !(c.is_whitespace() || matches!(c, '-' | '_' | '.'))).collect();
    let mut out = String::with_capacity(dropped.len());
    for (i, c) in dropped.iter().enumerate() {
        // 앞이 숫자가 아닌 자리에서 시작하는 0 들 가운데, 뒤에 숫자가 이어지는 것만 뗀다(폰의 `(?<!\d)0+(?=\d)`)
        if *c == '0' {
            let start = dropped[..i].iter().rev().take_while(|x| **x == '0').count();
            let before_run = i - start;
            let prev_digit = before_run > 0 && dropped[before_run - 1].is_ascii_digit();
            let next_digit = dropped[i + 1..].iter().find(|x| **x != '0').is_some_and(|x| x.is_ascii_digit());
            if !prev_digit && next_digit {
                continue;
            }
        }
        out.push(*c);
    }
    out
}

// ── 한글 로마자(국립국어원 표기 — 음절 단위, 연음·ㄹㄹ 만) ─────────────────

const CHO: [&str; 19] = ["g", "kk", "n", "d", "tt", "r", "m", "b", "pp", "s", "ss", "", "j", "jj", "ch", "k", "t", "p", "h"];
const JUNG: [&str; 21] = ["a", "ae", "ya", "yae", "eo", "e", "yeo", "ye", "o", "wa", "wae", "oe", "yo", "u", "wo", "we", "wi", "yu", "eu", "ui", "i"];
const JONG: [&str; 28] = [
    "", "k", "k", "k", "n", "n", "n", "t", "l", "k", "m", "l", "l", "l", "p", "l", "m", "p", "p", "t", "t", "ng", "t", "t", "k", "t", "p", "t",
];

/// 받침 + 다음 초성 ㅇ → 받침이 다음 음절로 넘어갈 때의 소리
fn jong_liaison(j: u32) -> Option<&'static str> {
    Some(match j {
        1 => "g",
        2 => "kk",
        4 => "n",
        7 => "d",
        8 => "r",
        16 => "m",
        17 => "b",
        19 => "s",
        20 => "ss",
        22 => "j",
        23 => "ch",
        24 => "k",
        25 => "t",
        26 => "p",
        _ => return None,
    })
}

fn is_hangul(c: char) -> bool {
    ('\u{AC00}'..='\u{D7A3}').contains(&c)
}

/// 한글 → 로마자(`다나`→`dana`, `갈래`→`gallae`, `코노티`→`konoti`). 한글이 아닌 글자는 그대로
pub fn hangul_to_latin(s: &str) -> String {
    let cs: Vec<char> = s.chars().collect();
    let mut out = String::new();
    let mut carry: Option<u32> = None;
    for (i, &c) in cs.iter().enumerate() {
        if !is_hangul(c) {
            out.push(c);
            carry = None;
            continue;
        }
        let code = c as u32 - 0xAC00;
        let (cho, jung, jong) = (code / 588, (code % 588) / 28, code % 28);
        match carry {
            Some(j) if cho == 11 => out.push_str(jong_liaison(j).unwrap_or("")),
            _ => {
                let prev_l = i > 0 && is_hangul(cs[i - 1]) && (cs[i - 1] as u32 - 0xAC00) % 28 == 8;
                out.push_str(if cho == 5 && prev_l { "l" } else { CHO[cho as usize] });
            }
        }
        out.push_str(JUNG[jung as usize]);
        carry = None;
        if jong != 0 {
            let next_vowel = cs.get(i + 1).is_some_and(|n| is_hangul(*n) && (*n as u32 - 0xAC00) / 588 == 11) && jong_liaison(jong).is_some();
            if next_vowel {
                carry = Some(jong);
            } else {
                out.push_str(JONG[jong as usize]);
            }
        }
    }
    out
}

/// 발음 키 — `ph→p · f→p · v→b · z→j · th→t · c/q/ck→k · x→ks · ae→a · eo→o · eu→u`, 겹글자 하나로
pub fn key1(latin: &str) -> String {
    let s = latin
        .replace("ck", "k")
        .replace("ph", "p")
        .replace("th", "t")
        .replace(['c', 'q'], "k")
        .replace('f', "p")
        .replace('v', "b")
        .replace('z', "j")
        .replace('x', "ks")
        .replace("ae", "a")
        .replace("eo", "o")
        .replace("eu", "u");
    let mut out = String::with_capacity(s.len());
    let mut prev: Option<char> = None;
    for c in s.chars() {
        if Some(c) != prev {
            out.push(c);
        }
        prev = Some(c);
    }
    out
}

/// 한 해석의 세 키
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Keys {
    pub key0: String,
    pub latin: String,
    pub key1: String,
}

impl Keys {
    fn of(joined: &str) -> Keys {
        let k0 = key0(joined);
        let latin = key0(&hangul_to_latin(&k0));
        let k1 = key0(&key1(&latin));
        Keys { key0: k0, latin, key1: k1 }
    }
}

/// 말한 말 → 해석들(조사·접미사·숫자 말 변형, 중복 제거). 빈 해석은 뺀다
pub fn spoken_keys(spoken: &str) -> Vec<Keys> {
    let mut text = clean_text(spoken);
    if let Some(rest) = text.strip_prefix("the ") {
        text = rest.to_string();
    }
    let tokens: Vec<String> = if text.is_empty() { vec![] } else { text.split(' ').map(str::to_string).collect() };
    let mut seen: HashSet<Keys> = HashSet::new();
    let mut out = Vec::new();
    for v in last_token_variants(&tokens) {
        for n in number_variants(&v) {
            let joined = n.concat();
            if joined.is_empty() {
                continue;
            }
            let k = Keys::of(&joined);
            if k.key0.is_empty() {
                continue;
            }
            if seen.insert(k.clone()) {
                out.push(k);
            }
        }
    }
    out
}

/// 이름 → 키 하나. 조사·숫자 말 변형은 하지 않는다
pub fn name_keys(name: &str) -> Keys {
    Keys::of(&clean_text(name).replace(' ', ""))
}

/// 이름을 구분자로 나눈 토큰의 발음 키(토큰 경계에서 시작하는 일치를 가린다)
fn token_key1s(name: &str) -> Vec<String> {
    clean_text(name)
        .split(|c: char| c.is_whitespace() || matches!(c, '-' | '_' | '.'))
        .filter(|t| !t.is_empty())
        .map(|t| key0(&key1(&key0(&hangul_to_latin(t)))))
        .collect()
}

fn dir_tail(dir: Option<&str>) -> Option<String> {
    dir?.split(['/', '\\']).rfind(|p| !p.is_empty()).map(str::to_string)
}

// ── Jaro-Winkler ──────────────────────────────────────────────────────

pub fn jaro_winkler(a: &str, b: &str) -> f64 {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    if a == b {
        return 1.0;
    }
    let range = (a.len().max(b.len()) / 2).saturating_sub(1);
    let mut am = vec![false; a.len()];
    let mut bm = vec![false; b.len()];
    let mut matches = 0usize;
    for i in 0..a.len() {
        let lo = i.saturating_sub(range);
        let hi = (i + range).min(b.len() - 1);
        for j in lo..=hi {
            if bm[j] || a[i] != b[j] {
                continue;
            }
            am[i] = true;
            bm[j] = true;
            matches += 1;
            break;
        }
    }
    if matches == 0 {
        return 0.0;
    }
    let mut t = 0usize;
    let mut k = 0usize;
    for i in 0..a.len() {
        if !am[i] {
            continue;
        }
        while !bm[k] {
            k += 1;
        }
        if a[i] != b[k] {
            t += 1;
        }
        k += 1;
    }
    let m = matches as f64;
    let jaro = (m / a.len() as f64 + m / b.len() as f64 + (m - t as f64 / 2.0) / m) / 3.0;
    let prefix = a.iter().zip(b.iter()).take(4).take_while(|(x, y)| x == y).count();
    jaro + prefix as f64 * 0.1 * (1.0 - jaro)
}

// ── 해석 ──────────────────────────────────────────────────────────────

/// `spoken` 을 `entries` 에서 찾는다. `now_ms` 는 최근성 가산 기준
pub fn resolve(spoken: &str, entries: &[Entry], now_ms: i64) -> Resolved {
    let keys = spoken_keys(spoken);
    if keys.is_empty() || entries.is_empty() {
        return Resolved::of(Kind::NotFound);
    }
    let mut exact: Vec<Scored> = Vec::new();
    let mut fuzzy: Vec<Scored> = Vec::new();
    let mut jw: Vec<(String, f64)> = Vec::new();
    for e in entries {
        let nk = name_keys(&e.name);
        let tokens = token_key1s(&e.name);
        let mut is_exact = false;
        let mut best = 0.0f64;
        let mut best_jw = 0.0f64;
        for k in &keys {
            if k.key0 == nk.key0 || k.latin == nk.latin {
                is_exact = true;
            }
            let mut s = 0.0f64;
            if k.key1 == nk.key1 {
                s = SCORE_KEY1;
            } else if char_len(&k.key1) >= 3 {
                let boundary = (0..tokens.len()).any(|i| tokens[i..].concat().starts_with(&k.key1));
                if boundary {
                    s = SCORE_PREFIX;
                } else if nk.key1.contains(&k.key1) {
                    s = SCORE_INSIDE;
                }
            }
            let j = jaro_winkler(&k.key1, &nk.key1);
            best_jw = best_jw.max(j);
            if j >= JW_FLOOR {
                s = s.max(0.70 + 0.2 * (j - JW_FLOOR) / (1.0 - JW_FLOOR));
            }
            if let Some(f) = dir_tail(e.dir.as_deref()).filter(|f| !f.trim().is_empty()) {
                let fk = name_keys(&f).key1;
                if !fk.is_empty() {
                    if fk == k.key1 {
                        s = s.max(SCORE_FIELD_EQ);
                    } else if char_len(&k.key1) >= 3 && fk.contains(&k.key1) {
                        s = s.max(SCORE_FIELD_IN);
                    }
                }
            }
            best = best.max(s);
        }
        jw.push((e.name.clone(), best_jw));
        if is_exact {
            exact.push(Scored { idx: e.idx, name: e.name.clone(), score: SCORE_EXACT });
            continue;
        }
        if best <= 0.0 {
            continue;
        }
        let mut bonus = 0.0;
        if e.last_ms.is_some_and(|l| (now_ms - l).abs() <= 3_600_000) {
            bonus += 0.02;
        }
        if e.named {
            bonus += 0.01;
        }
        fuzzy.push(Scored { idx: e.idx, name: e.name.clone(), score: best + bonus });
    }
    // 정확 일치 — 하나면 옮기고, 여럿(조사 이중 해석이 둘 다 맞음)이면 되묻는다
    if exact.len() == 1 {
        let one = exact.remove(0);
        return Resolved { kind: Kind::Exact, pick: Some(one), candidates: vec![], similar: vec![] };
    }
    if exact.len() > 1 {
        exact.truncate(MAX_CANDIDATES);
        return Resolved { kind: Kind::Ambiguous, pick: None, candidates: exact, similar: vec![] };
    }
    fuzzy.sort_by(|a, b| b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal));
    let strong: Vec<Scored> = fuzzy.into_iter().filter(|f| f.score >= CANDIDATE_MIN).collect();
    if let Some(top) = strong.first() {
        let gap_ok = strong.len() == 1 || top.score - strong[1].score >= CONFIRM_GAP;
        if (top.score >= CONFIRM_MIN && gap_ok) || strong.len() == 1 {
            return Resolved { kind: Kind::Confirm, pick: Some(top.clone()), candidates: vec![], similar: vec![] };
        }
        return Resolved { kind: Kind::Ambiguous, pick: None, candidates: strong.into_iter().take(MAX_CANDIDATES).collect(), similar: vec![] };
    }
    jw.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    Resolved { similar: jw.into_iter().take(MAX_CANDIDATES).filter(|(_, s)| *s > 0.0).map(|(n, _)| n).collect(), ..Resolved::of(Kind::NotFound) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(name: &str) -> Entry {
        Entry { name: name.into(), ..Default::default() }
    }
    fn with_dir(name: &str, dir: &str) -> Entry {
        Entry { name: name.into(), dir: Some(dir.into()), ..Default::default() }
    }
    fn names(ns: &[&str]) -> Vec<Entry> {
        ns.iter().enumerate().map(|(i, n)| Entry { idx: i, ..e(n) }).collect()
    }

    /// 폰 `voice_name_match_test.dart` 의 세션 표(이름은 가짜 — 프로젝트·태그·별칭·PC 칸은 PC 쪽에 없어 폴더로 옮겼다).
    /// 변이 검사: 퍼지를 바로 옮기게 바꾸면 "코노티" 행, 조사 이중 해석을 끄면 "다나 영일이" 행이 빨개진다
    #[test]
    fn table_matches_the_phone_matcher() {
        let danas = names(&["dana-01", "dana-02"]);
        let table: Vec<(&str, Vec<Entry>, Kind, Option<&str>)> = vec![
            ("dana-02", danas.clone(), Kind::Exact, Some("dana-02")),
            ("다나 영이", danas.clone(), Kind::Exact, Some("dana-02")),
            ("다나 공이", danas.clone(), Kind::Exact, Some("dana-02")),
            ("dana two", danas.clone(), Kind::Exact, Some("dana-02")),
            ("다나 2", danas.clone(), Kind::Exact, Some("dana-02")),
            ("다나 영일이", names(&["dana-01", "dana-012"]), Kind::Ambiguous, None),
            ("다나 영일이", danas.clone(), Kind::Exact, Some("dana-01")),
            ("dana-02 세션으로", danas.clone(), Kind::Exact, Some("dana-02")),
            ("dana-02 쪽", danas.clone(), Kind::Exact, Some("dana-02")),
            ("다나", danas.clone(), Kind::Ambiguous, None),
            ("코노티", vec![with_dir("dana-02", "/work/conoti"), e("alarm")], Kind::Confirm, Some("dana-02")),
            ("코노티", names(&["conoti-web", "alarm"]), Kind::Confirm, Some("conoti-web")),
            ("api", names(&["api-refactor", "rapid"]), Kind::Confirm, Some("api-refactor")),
            ("xyz", names(&["dana-01", "docs", "api-refactor"]), Kind::NotFound, None),
            ("dana-02 쪽으로", danas.clone(), Kind::Exact, Some("dana-02")),
            ("dana-02 거", danas.clone(), Kind::Exact, Some("dana-02")),
            ("dana-02세션", danas.clone(), Kind::Exact, Some("dana-02")),
            ("dana-02 세션", danas.clone(), Kind::Exact, Some("dana-02")),
            ("dana-02로", danas.clone(), Kind::Exact, Some("dana-02")),
            ("dana-02에서", danas.clone(), Kind::Exact, Some("dana-02")),
            ("다나 이 세션", danas.clone(), Kind::Exact, Some("dana-02")),
            ("로그인 버그 세션으로", names(&["로그인 버그", "로그인 화면"]), Kind::Exact, Some("로그인 버그")),
            ("로그인", names(&["로그인 버그", "로그인 화면"]), Kind::Ambiguous, None),
            ("DANA-02", danas.clone(), Kind::Exact, Some("dana-02")),
            ("ｄａｎａ－０２", danas.clone(), Kind::Exact, Some("dana-02")),
            ("dana_02", danas.clone(), Kind::Exact, Some("dana-02")),
            ("dana 02", danas.clone(), Kind::Exact, Some("dana-02")),
            ("dana2", danas.clone(), Kind::Exact, Some("dana-02")),
            ("🚀 dana-02 !!", danas.clone(), Kind::Exact, Some("dana-02")),
            ("Api-Refactor", names(&["api-refactor"]), Kind::Exact, Some("api-refactor")),
            ("api refactor", names(&["api-refactor"]), Kind::Exact, Some("api-refactor")),
            ("docs", names(&["docs", "docs-site"]), Kind::Exact, Some("docs")),
            ("the dana two", danas.clone(), Kind::Exact, Some("dana-02")),
            ("dana two session", danas.clone(), Kind::Exact, Some("dana-02")),
            ("dana one", danas.clone(), Kind::Exact, Some("dana-01")),
            ("dana zero two", danas.clone(), Kind::Exact, Some("dana-02")),
            ("dana oh two", danas.clone(), Kind::Exact, Some("dana-02")),
            ("dana ゼロ に", danas.clone(), Kind::Exact, Some("dana-02")),
            ("dana いち", danas.clone(), Kind::Exact, Some("dana-01")),
            ("dana 二", danas.clone(), Kind::Exact, Some("dana-02")),
            ("dana-02 セッション", danas.clone(), Kind::Exact, Some("dana-02")),
            ("다나 둘", danas.clone(), Kind::Exact, Some("dana-02")),
            ("코노티 웹", names(&["conoti-web", "alarm"]), Kind::Confirm, Some("conoti-web")),
            ("코노티", names(&["conoti"]), Kind::Confirm, Some("conoti")),
            ("doc", names(&["docs"]), Kind::Confirm, Some("docs")),
            ("refactor", names(&["api-refactor", "ui-refactor"]), Kind::Ambiguous, None),
            ("orbit-mono", vec![with_dir("main work", "/code/orbit-mono"), e("docs")], Kind::Confirm, Some("main work")),
            ("", danas.clone(), Kind::NotFound, None),
            ("세션", danas.clone(), Kind::NotFound, None),
            ("이 세션", danas.clone(), Kind::NotFound, None),
            // 받아쓰기 꼴(설계 §8-9 — 실제 기기 받아쓰기는 미확인, 폰 매처와 같은 해석만 보장). 영어 이름을 한글로 적으면
            // 발음 키 일치라 되묻는다(폰과 같다) — 모델이 "alpha-02 맞아요?" 로 확인한 뒤 정확한 이름으로 다시 부른다
            ("알파 영이로", names(&["alpha-01", "alpha-02"]), Kind::Confirm, Some("alpha-02")),
            ("알파 공이", names(&["alpha-01", "alpha-02"]), Kind::Confirm, Some("alpha-02")),
            ("alpha 2로", names(&["alpha-01", "alpha-02"]), Kind::Exact, Some("alpha-02")),
            ("알파-02", names(&["알파-01", "알파-02"]), Kind::Exact, Some("알파-02")),
        ];
        for (spoken, list, kind, pick) in &table {
            let r = resolve(spoken, list, 0);
            assert_eq!(r.kind, *kind, "{spoken} → {:?} {:?}", r.kind, r.pick.as_ref().map(|p| &p.name));
            if let Some(p) = pick {
                assert_eq!(r.pick.as_ref().map(|x| x.name.as_str()), Some(*p), "{spoken}");
            }
            assert_eq!(r.moves(), *kind == Kind::Exact, "퍼지는 옮기지 않는다: {spoken}");
        }
        assert!(table.len() >= 50);
    }

    #[test]
    fn candidates_and_similar_are_capped_at_three() {
        let r = resolve("dana", &names(&["dana-01", "dana-02", "dana-03", "dana-04"]), 0);
        assert_eq!(r.kind, Kind::Ambiguous);
        assert_eq!(r.candidates.len(), 3);
        let r = resolve("zzz", &names(&["dana-01", "dana-02", "docs", "api-refactor", "alarm"]), 0);
        assert_eq!(r.kind, Kind::NotFound);
        assert!(r.similar.len() <= 3);
        assert!(!resolve("dana-03", &names(&["dana-01", "dana-02"]), 0).moves());
    }

    #[test]
    fn normalization_units() {
        assert_eq!(hangul_to_latin("다나"), "dana");
        assert_eq!(hangul_to_latin("갈래"), "gallae", "ㄹ받침 + ㄹ초성 = ll");
        assert_eq!(hangul_to_latin("맥다나"), "maekdana");
        assert_eq!(hangul_to_latin("코노티"), "konoti");
        assert_eq!(hangul_to_latin("한국어"), "hangugeo");
        assert_eq!(hangul_to_latin("dana"), "dana");
        let k = |s: &str| name_keys(s).key1;
        assert_eq!(k("conoti"), k("코노티"));
        assert_eq!(k("mac dana"), k("맥다나"));
        assert_eq!(key0("dana02"), key0("dana2"));
        assert_eq!(key0("v1.0"), "v10");
        assert_eq!(key0("a007b"), "a7b");
        assert_eq!(key0("100"), "100", "숫자 안의 0 은 그대로");
        let latins: HashSet<String> = spoken_keys("다나 영일이").into_iter().map(|k| k.latin).collect();
        assert!(latins.contains("dana1") && latins.contains("dana12"));
        assert!(!spoken_keys("이 세션").iter().any(|k| k.key0.contains('2')), "단독 '이' 는 숫자가 아니다");
        assert!((jaro_winkler("martha", "marhta") - 0.961).abs() < 0.001);
        assert_eq!(jaro_winkler("abc", "abc"), 1.0);
        assert_eq!(jaro_winkler("", "abc"), 0.0);
    }

    #[test]
    fn recency_bonus_alone_never_turns_a_tie_into_a_pick() {
        let now = 10_000_000;
        let mut list = names(&["api-refactor", "api-review"]);
        assert_eq!(resolve("api", &list, now).kind, Kind::Ambiguous);
        list[1].last_ms = Some(now - 60_000);
        list[1].named = true;
        // 가산은 작다(0.03) — 문턱 차이(0.08)를 넘기지 못하면 여전히 되묻는다
        assert_eq!(resolve("api", &list, now).kind, Kind::Ambiguous);
    }
}
