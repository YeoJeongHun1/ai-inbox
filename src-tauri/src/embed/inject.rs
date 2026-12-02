//! 웹뷰 초기화 스크립트 — 자식 토큰을 `window.__CONOTI_EMBED__ = {v:1, access_token, refresh_token}` 으로 넣는다(웹 `takeInjectedTokens`).
//!
//! 겹겹의 조건(모두 스크립트 안에서 — 문서가 열릴 때마다 Tauri 가 다시 돌린다):
//! - **메인 프레임만**: Tauri `initialization_script` 는 macOS·Linux 에서 메인 프레임에만 붙지만 **Windows 는 하위 프레임에도 붙는다** —
//!   그래서 `window.top === window` 를 함께 본다.
//! - **정확한 출처**: `location.origin === "<출처>"`(운영 `https://conoti.app`, 개발 서버 기능 빌드의 dev 면 개발 서버) · 경로 `/app` 아래 ·
//!   끝 화면(`/app/embed-ended`) 아님. `location`·`window.top` 은 페이지가 바꿀 수 없는 속성이고, 이 스크립트는 페이지 스크립트보다 먼저 돈다.
//! - **창마다 한 번**: 넣으면서 sessionStorage `conoti.embed.inj` 표식을 남기고 표식이 있으면 넣지 않는다 — 새로고침·다음 문서는 웹이
//!   sessionStorage `conoti.embed.rt`(회전된 자식 refresh)로 잇는다(계약 5판 ①: PC 는 첫 주입 뒤 재주입하지 않는다). 저장소를 못 쓰는 문서를
//!   위한 뒷받침으로 만든 때부터 [`INJECT_WINDOW_MS`] 가 지나면 넣지 않는다.
//! - 값은 JSON 호환 `\uXXXX` 이스케이프로만 싣는다([`js_str`] — 따옴표·역슬래시·`</script>`·U+2028/2029·제어 문자가 문자열을 깨지 못한다).
//! - **부모(데스크톱 로그인)의 access·refresh 는 어떤 꼴로도 넣지 않는다** — 넣는 것은 web-handoff 가 준 자식 한 쌍뿐.
//!
//! Rust 쪽 사본: 스크립트는 처음부터 토큰 길이로 계산한 정확한 용량의 `Zeroizing` 버퍼 하나에 바로 쓴다 — 토큰을 이스케이프한 임시 문자열이
//! 없고([`js_str_into`]), 버퍼가 커지며 옛 버퍼를 지우지 않고 놓는 재할당도 없다(시험이 길이 = 용량을 본다). 창에 넘길 때는 복사하지 않고
//! 그 버퍼를 통째로 Tauri 에 옮긴다([`InitScript::into_webview`]) — 그 뒤 Rust 쪽에는 사본이 없다.
//!
//! 한계(정직하게): Tauri·웹뷰는 등록한 초기화 스크립트를 창 수명 동안 보관하고 지우는 API 가 없다 — 스크립트 원문(자식 토큰 포함)은 그 창이
//! 닫힐 때까지 Tauri(Rust 힙)·웹뷰 메모리에 남고, 놓을 때 지우지(zeroize) 않는다(창 만들기가 실패해 Tauri 가 버린 경우도). 위 조건이 첫 문서
//! 밖에서는 값을 내놓지 않게 하고, 토큰은 24시간이 상한인 창 전용 세션이다.

use std::fmt::Write as _;

use zeroize::Zeroizing;

use super::policy::{Origin, ENDED_PATH};
use crate::account_login::http::TokenPair;

/// 웹이 읽는 전역 이름(웹 `EMBED_GLOBAL`)
pub const GLOBAL: &str = "__CONOTI_EMBED__";
/// 주입 객체의 판(웹 모양 `{ v: 1, … }`)
pub const VERSION: u32 = 1;
/// 창마다 한 번 표식(sessionStorage 열쇠)
pub const MARK_KEY: &str = "conoti.embed.inj";
/// 창을 만든 때부터 이 시간이 지나면 넣지 않는다(밀리초)
pub const INJECT_WINDOW_MS: i64 = 3 * 60 * 1000;

/// 자식 토큰이 든 스크립트 — `Debug` 는 값을 찍지 않고, 놓을 때 메모리를 지운다
pub struct InitScript(Zeroizing<String>);

impl InitScript {
    /// 창에 넘긴다 — 버퍼를 복사하지 않고 통째로 옮긴다(남는 것은 빈 문자열). 받은 쪽(Tauri)이 창 수명 동안 보관한다(머리 주석의 한계)
    pub fn into_webview(mut self) -> String {
        std::mem::take(&mut *self.0)
    }

    /// 토큰이 없는 스크립트(자체 시험의 웹 스모크 관찰 스크립트) — 개발 서버 기능 빌드만
    #[cfg(feature = "dev-server")]
    pub fn plain(s: String) -> InitScript {
        InitScript(Zeroizing::new(s))
    }

    /// 시험 전용 — 값 확인
    #[cfg(test)]
    pub fn expose(&self) -> &str {
        &self.0
    }

    /// 시험 전용 — 버퍼 용량(재할당이 없었는지)
    #[cfg(test)]
    pub fn capacity(&self) -> usize {
        self.0.capacity()
    }
}

impl std::fmt::Debug for InitScript {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "InitScript({}자, <가림>)", self.0.len())
    }
}

fn js_plain(c: char) -> bool {
    c.is_ascii_alphanumeric() || " -_.~+/=:@!$*,;".contains(c)
}

/// [`js_str`] 결과의 정확한 길이(바이트) — 그대로 두는 글자 1 · 나머지는 UTF-16 단위마다 6(`\uXXXX`) · 따옴표 2
pub fn js_str_len(s: &str) -> usize {
    2 + s.chars().map(|c| if js_plain(c) { 1 } else { 6 * c.len_utf16() }).sum::<usize>()
}

/// [`js_str`] 를 `out` 에 바로 쓴다 — 임시 문자열을 만들지 않는다(비밀 값의 이스케이프 사본이 따로 남지 않게)
pub fn js_str_into(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        if js_plain(c) {
            out.push(c);
        } else {
            let mut buf = [0u16; 2];
            for u in c.encode_utf16(&mut buf) {
                let _ = write!(out, "\\u{:04x}", u);
            }
        }
    }
    out.push('"');
}

/// 자바스크립트 문자열 글자(큰따옴표 포함) — 영숫자와 `-_.~+/=:@!$*,;` 와 빈칸 밖은 모두 `\uXXXX`(BMP 밖은 대리 쌍). JSON 으로도 그대로 읽힌다
pub fn js_str(s: &str) -> String {
    let mut out = String::with_capacity(js_str_len(s));
    js_str_into(&mut out, s);
    out
}

/// 주입 스크립트 — `deadline_ms`(벽시계 밀리초) 뒤에는 넣지 않는다. 토큰이 없는 앞·뒤 토막을 먼저 만들고, 정확한 용량의 `Zeroizing` 버퍼
/// 하나에 토큰을 바로 이스케이프해 넣는다(재할당 없음 — 머리 주석)
pub fn script(origin: &Origin, child: &TokenPair, deadline_ms: i64) -> InitScript {
    let head = format!(
        "(function(){{try{{if(window.top!==window)return;if(location.origin!=={})return;\
         var p=location.pathname;if(p!==\"/app\"&&p.indexOf(\"/app/\")!==0)return;if(p==={})return;\
         if(!(Date.now()<{deadline_ms}))return;var ss=null;try{{ss=window.sessionStorage;}}catch(e){{}}var k={};\
         try{{if(ss&&ss.getItem(k)===\"1\")return;if(ss)ss.setItem(k,\"1\");}}catch(e){{}}var v=Object.freeze({{v:{VERSION},access_token:",
        js_str(&origin.serialize()),
        js_str(ENDED_PATH),
        js_str(MARK_KEY)
    );
    const MID: &str = ",refresh_token:";
    let tail = format!("}});Object.defineProperty(window,{},{{value:v,writable:true,configurable:true,enumerable:false}});}}catch(e){{}}}})();", js_str(GLOBAL));
    let (a, r) = (child.access.expose(), child.refresh.expose());
    let cap = head.len() + js_str_len(a) + MID.len() + js_str_len(r) + tail.len();
    let mut s = Zeroizing::new(String::with_capacity(cap));
    let cap0 = s.capacity();
    s.push_str(&head);
    js_str_into(&mut s, a);
    s.push_str(MID);
    js_str_into(&mut s, r);
    s.push_str(&tail);
    debug_assert!(s.len() == cap && s.capacity() == cap0, "주입 스크립트 버퍼가 다시 할당됐다");
    InitScript(s)
}
