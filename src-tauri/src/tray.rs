//! 상태별 트레이 아이콘(0.12.0) — 코노티 앱 아이콘에서 만든 파생 자산(`icons/tray.png` · `icons/tray/`, 생성 `scripts/make-icons.py`).
//! 모양은 'C' 종이(핀 포함 한 덩어리) + 반짝이 실루엣, 상태 표시는 그림에 들어 있다 — 바꾸려면 그 스크립트에서.
//!
//! - macOS: 템플릿(검정 + 알파만) — `icon_as_template(true)` 면 시스템이 라이트=검정·다크=흰색으로 칠한다.
//! - Windows·리눅스: 컬러(템플릿 개념이 없어 검정 그림은 어두운 작업 표시줄에서 안 보였다).
//! - 상태는 색만이 아니라 모양으로도 가른다: working = 오른쪽 위 작은 점 · needs-reply = 큰 점 + 고리 · offline = 흐림 + 대각선.
//!
//! 고르는 순서는 [`pick`] — 응답 필요 > 폰 연결 끊김 > 작업 중 > 쉼. 같은 모습이면 다시 그리지 않는다([`Board`] 가 그려 둔 모습을 기억).
//! 그리기는 메인 스레드에서만, 상태판 잠금 밖에서 — 잠금을 쥔 채 메인 스레드를 기다리지 않는다([`request`]).

use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TrayState {
    Idle,
    Working,
    NeedsReply,
    Offline,
}

/// 폰 연결을 켰는데 이만큼 넘게 중계 서버에 붙지 못하면 끊김. 잠깐 끊겼다 다시 붙는 것(다시 붙기 대기 1~30초)으로 아이콘이 깜박이지 않게.
pub const OFFLINE_AFTER: Duration = Duration::from_secs(45);

/// 응답 필요(확인 필요 요청) > 폰 연결 끊김 > 작업 중 > 쉼.
/// 끊김을 작업 중보다 앞에 두는 것은 — 작업 중은 사용자가 시킨 일이라 알고 있지만, 끊김은 폰으로 알림·답이 안 간다는 모르는 고장이라서다.
pub fn pick(attention: i64, active: i64, offline: bool) -> TrayState {
    if attention > 0 {
        TrayState::NeedsReply
    } else if offline {
        TrayState::Offline
    } else if active > 0 {
        TrayState::Working
    } else {
        TrayState::Idle
    }
}

/// 폰 연결 상태 — 아이콘(끊김이면 흐림 + 사선)과 툴팁 끝말을 정한다
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Link {
    /// 붙어 있음 · 폰 연결을 안 씀 · 잠깐 끊겨 다시 붙는 중(유예 안)
    Ok,
    /// 붙는 중·오류가 [`OFFLINE_AFTER`] 넘게 이어짐
    Down,
    /// 서버가 이 판을 끊음(`bye: upgrade`) — 기다려도 안 붙는다. 앱 업데이트가 필요하다
    Upgrade,
}

/// 중계 상태가 정상인가 — `off`(폰 연결을 안 씀)·`online`·`""`(중계 스레드가 아직 안 정함).
/// 중계 스레드(`relay::client::set_status`)가 이것으로 정상에서 벗어난 순간(`Status.down_since`)을 남긴다.
pub fn link_ok(relay_state: &str) -> bool {
    matches!(relay_state, "off" | "online" | "")
}

/// 중계 상태(`relay::Status`)로 폰 연결 상태를 정한다. `down_since` = 중계가 정상에서 벗어난 단조 시각(중계 스레드가 상태를 바꿀 때 남긴다).
/// 유예 [`OFFLINE_AFTER`] 를 트레이가 **들여다본 시각**(수집 틱)이 아니라 이 시각부터 재므로, 수집 한 틱이 오래 걸려도(큰 백필)
/// 재연결 첫 순간에 바로 끊김이 뜨지 않는다. 벗어난 시각을 모르면 끊김으로 단정하지 않는다.
pub fn link(relay_state: &str, down_since: Option<Instant>, now: Instant) -> Link {
    if link_ok(relay_state) {
        return Link::Ok;
    }
    if relay_state == "upgrade" {
        return Link::Upgrade;
    }
    match down_since {
        Some(t) if now.saturating_duration_since(t) >= OFFLINE_AFTER => Link::Down,
        _ => Link::Ok,
    }
}

/// 배지 수 — 트레이 제목·툴팁·Dock 배지·아이콘의 재료
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Counts {
    pub attention: i64,
    pub active: i64,
    pub unread: i64,
    /// 반드시 답해야 할 사항(`must::count`): 답하거나 [답하지 않겠습니다]를 고르기 전까지 줄지 않는다(읽음과 무관)
    pub must: i64,
    /// 위임 허용 창이 답을 기다리는 요청 수(이미지 `image_job::PENDING` + 작업 `delegate_job::PENDING`) — 반드시 답해야 할 사항처럼 "!N" 에 더한다
    pub image: i64,
    /// 항상 허용 표시 — 아래 8비트 이미지(`image_auto::tray_mark`) · 위 8비트 작업(`delegate_auto::tray_mark`), 각 `allow_store::bits`
    /// (상태 0 꺼짐 · 1 켜짐 · 2 멈춤 + 무기한 · 상한 없음 · 과속 방지 꺼짐 · 모두 제한 없음). 켜져 있으면 메뉴 막대 글자·툴팁·창 제목·메뉴 맨 위에 늘 보인다
    pub auto: u16,
}

/// 트레이·Dock 에 보일 모습 한 벌 — 메인 스레드가 이대로 그린다
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Look {
    pub state: TrayState,
    /// macOS 메뉴 막대 숫자(빈 문자열 = 없음)
    pub title: String,
    pub tooltip: String,
    /// macOS Dock 배지(None = 없음)
    pub badge: Option<i64>,
    /// 창 제목 — 반드시 답해야 할 사항이 있으면 "Conoti AI — 반드시 답해야 할 N"
    pub window: String,
    /// 트레이 메뉴의 이미지 요청 항목(글, 누를 수 있음) — 대기 요청이 있으면 "위임 요청 대기 N — 열기"
    pub image_menu: (String, bool),
    /// 트레이 메뉴 맨 위의 이미지 항상 허용 항목(글, 누를 수 있음) — 켜짐·멈춤이면 "… — 끄기"
    pub auto_menu: (String, bool),
    /// 트레이 메뉴 맨 위의 작업 항상 허용 항목 — 켜짐·멈춤이면 "… — 끄기"
    pub task_menu: (String, bool),
}

fn menu_of(what: &str, mark: u8) -> (String, bool) {
    use crate::allow_store::bits;
    match crate::allow_store::mark_text(mark) {
        Some(t) => (format!("{} {what} 항상 허용 {t} — 끄기", if mark & bits::STATE == bits::PAUSED { "⏸" } else { "⚠" }), true),
        // 꺼져 있으면 메뉴에서 빠진다(그리기가 넣고 뺀다) — 글은 쓰이지 않는다
        None => (format!("{what} 항상 허용 꺼짐"), false),
    }
}

/// 트레이 메뉴의 이미지 항상 허용 항목 — "⚠ 이미지 항상 허용 켜짐 · 무기한 · 제한 없음 — 끄기"
pub fn auto_menu(mark: u8) -> (String, bool) {
    menu_of("이미지", mark)
}

/// 트레이 메뉴의 작업 항상 허용 항목
pub fn task_menu(mark: u8) -> (String, bool) {
    menu_of("작업", mark)
}

/// 항상 허용이 켜져 있을 때 메뉴 막대 글자·툴팁·창 제목 머리 — ("🖼🤝자동", "이미지 항상 허용 켜짐 · 무기한 / 작업 항상 허용 켜짐 · 제한 없음")
fn auto_mark(c: u16) -> Option<(String, String)> {
    use crate::allow_store::{bits, mark_text};
    let (img, task) = ((c & 0xff) as u8, (c >> 8) as u8);
    let long: Vec<String> = [("이미지", img), ("작업", task)].iter().filter_map(|(w, m)| mark_text(*m).map(|t| format!("{w} 항상 허용 {t}"))).collect();
    if long.is_empty() {
        return None;
    }
    let on = |m: u8| m & bits::STATE == bits::ON;
    let icons = format!("{}{}", if img & bits::STATE != 0 { "🖼" } else { "" }, if task & bits::STATE != 0 { "🤝" } else { "" });
    Some((format!("{icons}{}", if on(img) || on(task) { "자동" } else { "멈춤" }), long.join(" / ")))
}

/// 트레이 메뉴의 이미지 요청 항목
pub fn image_menu(n: i64) -> (String, bool) {
    if n > 0 {
        (format!("🖼 위임 요청 대기 {n} — 열기"), true)
    } else {
        ("위임 요청 대기 없음".into(), false)
    }
}

impl Look {
    /// 트레이를 처음 만들 때의 모습 — `build_tray` 가 이대로 그리고 [`Board::painted`] 로 적는다
    pub fn start() -> Look {
        Look {
            state: TrayState::Idle,
            title: String::new(),
            tooltip: "Conoti AI".into(),
            badge: None,
            window: crate::brand::PRODUCT.into(),
            image_menu: image_menu(0),
            auto_menu: auto_menu(0),
            task_menu: task_menu(0),
        }
    }
}

/// 배지 수와 폰 연결 상태로 보일 모습을 정한다. 반드시 답해야 할 사항(`must`)이 있으면 메뉴 막대 숫자는 "!N"(색이 아니라 글자로)이 앞서고
/// 아이콘은 응답 필요 모양, 툴팁·창 제목 첫머리에 "반드시 답해야 할 N"
/// 이미지 위임 허용 창 대기(`image`)도 반드시 답해야 할 사항으로 센다 — "!N" 의 N·아이콘·배지에 더하고, 툴팁·창 제목에 따로 적는다
pub fn look(c: Counts, l: Link) -> Look {
    let must_all = c.must + c.image;
    let title = if must_all > 0 {
        format!("!{must_all}")
    } else if c.attention > 0 {
        format!("❓{}", c.attention)
    } else if c.unread > 0 {
        c.unread.to_string()
    } else {
        String::new()
    };
    let n = c.unread + c.attention.max(c.must) + c.image;
    let must = if c.must > 0 { format!("반드시 답해야 할 {} · ", c.must) } else { String::new() };
    let image = if c.image > 0 { format!("위임 요청 대기 {} · ", c.image) } else { String::new() };
    let window = match (c.must > 0, c.image > 0) {
        (true, true) => format!("{} — 반드시 답해야 할 {} · 위임 요청 대기 {}", crate::brand::PRODUCT, c.must, c.image),
        (true, false) => format!("{} — 반드시 답해야 할 {}", crate::brand::PRODUCT, c.must),
        (false, true) => format!("{} — 위임 요청 대기 {}", crate::brand::PRODUCT, c.image),
        (false, false) => crate::brand::PRODUCT.into(),
    };
    let (title, tooltip, window) = match auto_mark(c.auto) {
        None => (title, format!("Conoti AI — {image}{must}안 읽음 {} · 확인 필요 {} · 진행 중 {}{}", c.unread, c.attention, c.active, note(l)), window),
        Some((short, long)) => (
            if title.is_empty() { short.clone() } else { format!("{short} {title}") },
            format!("Conoti AI — ⚠ {long} · {image}{must}안 읽음 {} · 확인 필요 {} · 진행 중 {}{}", c.unread, c.attention, c.active, note(l)),
            format!("{window} · ⚠ {long}"),
        ),
    };
    Look {
        state: pick(c.attention.max(must_all), c.active, l != Link::Ok),
        title,
        tooltip,
        badge: (n > 0).then_some(n),
        window,
        image_menu: image_menu(c.image),
        auto_menu: auto_menu((c.auto & 0xff) as u8),
        task_menu: task_menu((c.auto >> 8) as u8),
    }
}

/// 트레이 상태판 — 마지막 배지 수 · 정한 모습 · 메인 스레드가 그려 둔 모습. **잠금 안에서는 계산만 한다**([`request`]).
pub struct Board {
    counts: Counts,
    want: Option<Look>,
    shown: Option<Look>,
    /// 메인 스레드가 지금(잠금 밖에서) 그리고 있는 모습 — 그리기가 끝나면 `shown` 이 된다. 그새 정한 값은 이것과 비교한다
    drawing: Option<Look>,
    /// 그리기 작업이 메인 스레드 큐에 걸려 있다 — 또 걸지 않는다(그 작업이 돌 때의 최신 값을 그린다)
    posted: bool,
}

impl Board {
    pub const fn new() -> Board {
        Board { counts: Counts { attention: 0, active: 0, unread: 0, must: 0, image: 0, auto: 0 }, want: None, shown: None, drawing: None, posted: false }
    }

    /// 메인 스레드가 그린 모습을 적는다(그리기 작업 · `build_tray`)
    pub fn painted(&mut self, l: Look) {
        self.shown = Some(l);
        self.drawing = None;
    }

    /// 보일 모습을 다시 정한다. 돌려주는 값 = 그리기 작업을 새로 걸어야 하나.
    /// 비교 대상은 곧 보일 모습 — 그리는 중이면 그 모습, 아니면 그려진 모습. 그려진 모습(S0)과만 비교하면, W1 을 그리는 동안 S0 으로
    /// 되돌린 갱신이 "그대로"로 보여 작업을 안 걸고 트레이가 W1 에 머문다
    fn wish(&mut self, counts: Option<Counts>, image: Option<(i64, u16)>, l: Link) -> bool {
        if let Some(c) = counts {
            // 배지 수(DB)와 이미지 대기 수·항상 허용 표시(이미지 스레드)는 따로 온다 — 배지 수만 오면 이미지 쪽은 그대로
            let (keep, auto) = (self.counts.image, self.counts.auto);
            self.counts = Counts { image: keep, auto, ..c };
        }
        if let Some((i, a)) = image {
            self.counts.image = i;
            self.counts.auto = a;
        }
        let want = look(self.counts, l);
        let soon = self.drawing.as_ref().or(self.shown.as_ref());
        let changed = soon != Some(&want);
        self.want = Some(want);
        if changed && !self.posted {
            self.posted = true;
            true
        } else {
            false
        }
    }

    /// 메인 스레드: 그릴 것(정한 모습, 지금 그려진 모습). 이미 그렇게 그려져 있으면 None. 고른 모습은 그리는 중으로 적는다
    fn take(&mut self) -> Option<(Look, Option<Look>)> {
        self.posted = false;
        let want = self.want.clone()?;
        if self.shown.as_ref() == Some(&want) {
            return None;
        }
        self.drawing = Some(want.clone());
        Some((want, self.shown.clone()))
    }
}

fn lock(b: &Mutex<Board>) -> MutexGuard<'_, Board> {
    b.lock().unwrap_or_else(|e| e.into_inner())
}

/// 트레이·Dock 을 맞춘다 — **아무 스레드에서나** 부른다.
///
/// 교착 방지: tauri 2.11.6 의 트레이 setter(`set_icon`·`set_tooltip`·`set_title` …)는 다른 스레드에서 부르면 메인 스레드에 넘기고
/// 끝날 때까지 **기다린다**(`run_item_main_thread!`, 메인 스레드에서 부르면 그 자리에서 돈다). 예전엔 이 상태판 잠금을 쥔 채 `set_icon` 을 불러,
/// 같은 순간 메인 스레드의 동기 명령(`mark_read`)·트레이 메뉴가 `refresh_badges` → 여기로 잠금을 기다리면 서로 영영 기다렸다.
/// 이제 잠금 안에서는 계산만 하고(`wish`), 그리기는 잠금을 놓은 뒤 `post`(= `run_on_main_thread`)로 메인 스레드 큐에 **걸기만** 한다
/// — 건 쪽은 기다리지 않는다. 그리기([`flush`] → `paint`)는 메인 스레드에서만 돌아 setter 도 기다리지 않는다.
/// 그래서 잠금을 쥔 채 메인 스레드를 기다리는 스레드가 없다.
///
/// `post` 가 작업을 못 걸면(false — 앱 종료 중) "걸어 둠"을 풀어 다음 갱신이 다시 건다.
pub fn request(
    board: &'static Mutex<Board>,
    counts: Option<Counts>,
    image: Option<(i64, u16)>,
    l: Link,
    post: impl FnOnce(Box<dyn FnOnce() + Send>) -> bool,
    paint: impl FnOnce(&Look, Option<&Look>) -> bool + Send + 'static,
) {
    if !lock(board).wish(counts, image, l) {
        return;
    }
    // 잠금은 위 줄에서 놓았다 — 메인 스레드에서 불렸으면 `post` 가 그 자리에서 flush 를 돌리고, flush 는 다시 잠근다
    if !post(Box::new(move || flush(board, paint))) {
        lock(board).posted = false;
    }
}

/// 메인 스레드에서만 — 정한 모습을 그린다. `paint(정한 모습, 그려진 모습)` 이 바뀐 것만 그리고 true(트레이가 아직 없으면 false — 다음 갱신이 다시 건다).
/// 그리는 동안은 잠그지 않는다 — 그새 다른 스레드가 값을 바꾸면 그 스레드가 새 작업을 건다(이 작업이 "걸어 둠"을 먼저 풀었고,
/// 비교는 그리는 중인 모습과 한다 — [`Board::wish`]). 그리기에 실패하면 그리는 중 표시를 지워 다음 갱신이 다시 건다.
pub fn flush(board: &Mutex<Board>, paint: impl FnOnce(&Look, Option<&Look>) -> bool) {
    let Some((want, shown)) = lock(board).take() else { return };
    let ok = paint(&want, shown.as_ref());
    let mut b = lock(board);
    if ok {
        b.painted(want);
    } else {
        b.drawing = None;
    }
}

/// macOS 템플릿(44px = 메뉴 막대 22pt @2x). 쉼은 `icons/tray.png`(= tray-mac-idle@2x)
const MAC: [&[u8]; 4] = [
    include_bytes!("../icons/tray.png"),
    include_bytes!("../icons/tray/tray-mac-working@2x.png"),
    include_bytes!("../icons/tray/tray-mac-needs-reply@2x.png"),
    include_bytes!("../icons/tray/tray-mac-offline@2x.png"),
];

/// Windows·리눅스 컬러(32px — 시스템이 배율에 맞춰 줄인다)
const COLOR: [&[u8]; 4] = [
    include_bytes!("../icons/tray/tray-win-idle-32.png"),
    include_bytes!("../icons/tray/tray-win-working-32.png"),
    include_bytes!("../icons/tray/tray-win-needs-reply-32.png"),
    include_bytes!("../icons/tray/tray-win-offline-32.png"),
];

/// 이 OS 에서 아이콘을 템플릿으로 그리나(macOS 만)
pub const TEMPLATE: bool = cfg!(target_os = "macos");

fn index(s: TrayState) -> usize {
    match s {
        TrayState::Idle => 0,
        TrayState::Working => 1,
        TrayState::NeedsReply => 2,
        TrayState::Offline => 3,
    }
}

fn bytes_for(s: TrayState, mac: bool) -> &'static [u8] {
    if mac {
        MAC[index(s)]
    } else {
        COLOR[index(s)]
    }
}

pub fn image(s: TrayState) -> tauri::Result<tauri::image::Image<'static>> {
    tauri::image::Image::from_bytes(bytes_for(s, TEMPLATE))
}

/// 툴팁 끝에 붙는 폰 연결 한 줄(빈 문자열 = 덧붙이지 않음). 아이콘이 응답 필요를 앞세워도 툴팁은 연결 상태를 알린다.
/// 업데이트가 필요해 서버가 끊은 것은 "끊김"이 아니라 설정 화면(`업데이트 필요`)과 같은 말로.
pub fn note(l: Link) -> &'static str {
    match l {
        Link::Ok => "",
        Link::Down => " · 폰 연결 끊김",
        Link::Upgrade => " · 폰 연결 멈춤(앱 업데이트 필요)",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [TrayState; 4] = [TrayState::Idle, TrayState::Working, TrayState::NeedsReply, TrayState::Offline];

    #[test]
    fn priority_needs_reply_then_offline_then_working() {
        assert_eq!(pick(0, 0, false), TrayState::Idle);
        assert_eq!(pick(0, 3, false), TrayState::Working);
        assert_eq!(pick(0, 3, true), TrayState::Offline);
        assert_eq!(pick(2, 3, true), TrayState::NeedsReply);
        assert_eq!(pick(1, 0, false), TrayState::NeedsReply);
    }

    #[test]
    fn offline_only_after_grace_and_never_when_phone_link_is_off() {
        let t0 = Instant::now();
        // 켜자마자 붙는 중(앱을 켠 순간부터 벗어나 있음) — 아직 아니다
        assert_eq!(link("connecting", Some(t0), t0), Link::Ok);
        assert_eq!(link("error", Some(t0), t0 + Duration::from_secs(44)), Link::Ok);
        assert_eq!(link("error", Some(t0), t0 + OFFLINE_AFTER), Link::Down);
        // 다시 붙었다가(t0+60) 또 끊기면 그 순간부터 새로 — 짧은 끊김(다시 붙기 대기)은 깜박이지 않는다
        let again = t0 + Duration::from_secs(61);
        assert_eq!(link("error", Some(again), again), Link::Ok);
        assert_eq!(link("connecting", Some(again), t0 + Duration::from_secs(90)), Link::Ok);
        assert_eq!(link("connecting", Some(again), t0 + Duration::from_secs(106)), Link::Down);
        // 벗어난 시각을 모르면(중계 스레드가 아직 안 남김) 끊김으로 단정하지 않는다
        assert_eq!(link("connecting", None, t0 + Duration::from_secs(3600)), Link::Ok);
    }

    /// 유예 45초는 중계가 정상에서 벗어난 순간(중계 스레드가 단조 시각으로 남김)부터 잰다 — 트레이가 언제 들여다봤는지(수집 틱)와 무관.
    /// 예전엔 마지막으로 정상을 **본** 시각부터 재서, 수집 한 틱이 45초를 넘기면(큰 백필) 그동안 online 이었어도 재연결 첫 순간에 바로 끊김이 떴다.
    #[test]
    fn grace_counts_from_when_relay_left_online_not_from_last_tick() {
        let t0 = Instant::now();
        // 수집 틱이 50초 걸렸다 — t0 에 online 을 본 뒤 다음 관찰은 t0+50. 중계는 t0+49 에 끊겼다
        let left = t0 + Duration::from_secs(49);
        assert_eq!(link("connecting", Some(left), t0 + Duration::from_secs(50)), Link::Ok, "끊긴 지 1초인데 바로 끊김");
        assert_eq!(link("error", Some(left), left + Duration::from_secs(44)), Link::Ok);
        assert_eq!(link("error", Some(left), left + OFFLINE_AFTER), Link::Down);
        // 정상·폰 연결 끔은 끊김이 아니다(남은 시각이 있어도)
        assert_eq!(link("online", Some(t0), t0 + Duration::from_secs(3600)), Link::Ok);
        assert_eq!(link("off", None, t0 + Duration::from_secs(3600)), Link::Ok);
        // 서버가 이 판을 끊음 — 기다려도 안 붙으니 바로, 끊김과 다른 이유로
        assert_eq!(link("upgrade", Some(t0), t0), Link::Upgrade);
        assert!(link_ok("off") && link_ok("online") && link_ok("") && !link_ok("connecting") && !link_ok("upgrade"));
    }

    /// 업데이트가 필요해 끊긴 것은 "폰 연결 끊김"이 아니다(설정 화면의 "업데이트 필요"와 같은 말)
    #[test]
    fn tooltip_names_the_reason() {
        let c = Counts { attention: 1, active: 2, unread: 3, must: 0, image: 0, auto: 0 };
        assert_eq!(look(c, Link::Ok).tooltip, "Conoti AI — 안 읽음 3 · 확인 필요 1 · 진행 중 2");
        assert!(look(c, Link::Down).tooltip.ends_with(" · 폰 연결 끊김"));
        let up = look(c, Link::Upgrade).tooltip;
        assert!(up.contains("업데이트 필요") && !up.contains("끊김"), "{up}");
        // 아이콘은 응답 필요가 먼저, 제목은 확인 필요 수, 배지는 안 읽음 + 확인 필요
        let l = look(c, Link::Upgrade);
        assert_eq!((l.state, l.title.as_str(), l.badge), (TrayState::NeedsReply, "❓1", Some(4)));
        let quiet = look(Counts { attention: 0, active: 0, unread: 0, must: 0, image: 0, auto: 0 }, Link::Upgrade);
        assert_eq!((quiet.state, quiet.title.as_str(), quiet.badge), (TrayState::Offline, "", None));
        assert_eq!(look(Counts { attention: 0, active: 1, unread: 5, must: 0, image: 0, auto: 0 }, Link::Ok).title, "5");
        assert_eq!(look(c, Link::Ok).window, "Conoti AI", "반드시 답해야 할 사항이 없으면 창 제목은 앱 이름만");
    }

    /// 반드시 답해야 할 사항 — 메뉴 막대는 "!N"(색이 아니라 글자), 아이콘은 응답 필요 모양, 툴팁·창 제목 첫머리에 수.
    /// 읽어서 확인 필요(`attention`)가 0 이 되어도 표시는 그대로다
    #[test]
    fn must_answer_shows_in_tray_title_tooltip_and_window_title() {
        let read_away = Counts { attention: 0, active: 0, unread: 0, must: 2, image: 0, auto: 0 };
        let l = look(read_away, Link::Ok);
        assert_eq!((l.state, l.title.as_str(), l.badge), (TrayState::NeedsReply, "!2", Some(2)));
        assert!(l.tooltip.starts_with("Conoti AI — 반드시 답해야 할 2 · "), "{}", l.tooltip);
        assert_eq!(l.window, "Conoti AI — 반드시 답해야 할 2");
        // 확인 필요와 겹치면 큰 쪽만 배지에(같은 물음을 두 번 세지 않게)
        let both = look(Counts { attention: 1, active: 1, unread: 3, must: 1, image: 0, auto: 0 }, Link::Down);
        assert_eq!((both.state, both.title.as_str(), both.badge), (TrayState::NeedsReply, "!1", Some(4)));
    }

    /// 이미지 위임 허용 창 대기 — "!N" 에 더하고 툴팁·창 제목·메뉴 항목에 따로. 배지 수만 다시 와도 이미지 수는 그대로
    #[test]
    fn image_requests_show_in_title_tooltip_window_and_menu() {
        let only = look(Counts { image: 1, ..Counts::default() }, Link::Ok);
        assert_eq!((only.state, only.title.as_str(), only.badge), (TrayState::NeedsReply, "!1", Some(1)));
        assert!(only.tooltip.starts_with("Conoti AI — 위임 요청 대기 1 · "), "{}", only.tooltip);
        assert_eq!(only.window, "Conoti AI — 위임 요청 대기 1");
        assert_eq!(only.image_menu, ("🖼 위임 요청 대기 1 — 열기".to_string(), true));
        let both = look(Counts { must: 2, image: 1, unread: 1, ..Counts::default() }, Link::Ok);
        assert_eq!(both.title, "!3");
        assert_eq!(both.window, "Conoti AI — 반드시 답해야 할 2 · 위임 요청 대기 1");
        assert_eq!(look(Counts::default(), Link::Ok).image_menu, ("위임 요청 대기 없음".to_string(), false));
        let mut b = Board::new();
        b.wish(None, Some((2, 0)), Link::Ok);
        b.wish(Some(Counts { unread: 4, ..Counts::default() }), None, Link::Ok);
        assert_eq!(b.counts.image, 2, "배지 수만 와도 이미지 대기 수는 유지");
        b.wish(None, Some((0, 0)), Link::Ok);
        assert_eq!((b.counts.image, b.counts.unread), (0, 4));
    }

    /// 이미지·작업 항상 허용 — 각각 켜짐·멈춤과 푼 것(무기한 · 상한 없음 · 과속 방지 꺼짐 · 제한 없음)을 메뉴 막대·툴팁·창 제목·메뉴에
    #[test]
    fn both_auto_allows_show_their_loosened_state_and_each_has_an_off_item() {
        use crate::allow_store::mark;
        let img = u16::from(mark(true, false, true, true, true, true));
        let task = u16::from(mark(true, false, true, false, false, false));
        let both = look(Counts { auto: img | (task << 8), ..Counts::default() }, Link::Ok);
        assert_eq!(both.title, "🖼🤝자동");
        assert!(both.tooltip.contains("⚠ 이미지 항상 허용 켜짐 · 무기한 · 제한 없음 / 작업 항상 허용 켜짐 · 무기한"), "{}", both.tooltip);
        assert_eq!(both.window, "Conoti AI · ⚠ 이미지 항상 허용 켜짐 · 무기한 · 제한 없음 / 작업 항상 허용 켜짐 · 무기한");
        assert_eq!(both.auto_menu, ("⚠ 이미지 항상 허용 켜짐 · 무기한 · 제한 없음 — 끄기".to_string(), true));
        assert_eq!(both.task_menu, ("⚠ 작업 항상 허용 켜짐 · 무기한 — 끄기".to_string(), true));
        let task_only = look(Counts { auto: u16::from(mark(true, true, false, false, true, false)) << 8, ..Counts::default() }, Link::Ok);
        assert_eq!((task_only.title.as_str(), task_only.auto_menu.1), ("🤝멈춤", false));
        assert_eq!(task_only.task_menu, ("⏸ 작업 항상 허용 멈춤 · 과속 방지 꺼짐 — 끄기".to_string(), true));
        let rate = look(Counts { auto: u16::from(mark(true, false, false, true, true, false)), ..Counts::default() }, Link::Ok);
        assert!(rate.window.ends_with("이미지 항상 허용 켜짐 · 상한 없음 · 과속 방지 꺼짐"));
        let off = look(Counts::default(), Link::Ok);
        assert_eq!((off.task_menu.1, off.title.as_str()), (false, ""));
        assert_eq!(Look::start().task_menu, task_menu(0));
    }

    /// 이미지 항상 허용 — 켜져 있는 동안 메뉴 막대 글자·툴팁·창 제목·메뉴 맨 위 "끄기"에 늘 보인다(멈춤도). 꺼지면 예전 모습 그대로
    #[test]
    fn auto_allow_shows_in_title_tooltip_window_and_menu_until_off() {
        let off = look(Counts { unread: 2, ..Counts::default() }, Link::Ok);
        assert_eq!((off.title.as_str(), off.window.as_str()), ("2", "Conoti AI"));
        assert_eq!(off.auto_menu, ("이미지 항상 허용 꺼짐".to_string(), false));
        let on = look(Counts { unread: 2, auto: 1, ..Counts::default() }, Link::Ok);
        assert_eq!(on.title, "🖼자동 2");
        assert!(on.tooltip.starts_with("Conoti AI — ⚠ 이미지 항상 허용 켜짐 · "), "{}", on.tooltip);
        assert_eq!(on.window, "Conoti AI · ⚠ 이미지 항상 허용 켜짐");
        assert_eq!(on.auto_menu, ("⚠ 이미지 항상 허용 켜짐 — 끄기".to_string(), true));
        assert_eq!(look(Counts { auto: 1, ..Counts::default() }, Link::Ok).title, "🖼자동", "숫자가 없어도 보인다");
        let paused = look(Counts { image: 1, auto: 2, ..Counts::default() }, Link::Ok);
        assert_eq!(paused.title, "🖼멈춤 !1");
        assert!(paused.auto_menu.1);
        assert!(paused.window.ends_with("⚠ 이미지 항상 허용 멈춤"));
        let mut b = Board::new();
        b.wish(None, Some((0, 1)), Link::Ok);
        b.wish(Some(Counts { unread: 4, ..Counts::default() }), None, Link::Ok);
        assert_eq!(b.counts.auto, 1, "배지 수만 와도 항상 허용 표시는 유지");
        b.wish(None, Some((0, 0)), Link::Ok);
        assert_eq!(b.counts.auto, 0);
    }

    /// 가짜 메인 스레드 — tauri 처럼, 메인 스레드에서 건 작업은 그 자리에서 돌고 다른 스레드에서 건 작업은 큐에 들어간다(건 쪽은 안 기다림)
    type Task = Box<dyn FnOnce() + Send>;
    struct Main {
        id: std::thread::ThreadId,
        tx: std::sync::mpsc::Sender<Task>,
    }
    impl Main {
        fn post(&self, task: Task) -> bool {
            if std::thread::current().id() == self.id {
                task();
                true
            } else {
                self.tx.send(task).is_ok()
            }
        }
    }
    fn spawn_main() -> (Arc<Main>, std::thread::JoinHandle<()>) {
        let (tx, rx) = std::sync::mpsc::channel::<Task>();
        let h = std::thread::spawn(move || {
            while let Ok(t) = rx.recv() {
                t();
            }
        });
        (Arc::new(Main { id: h.thread().id(), tx }), h)
    }
    /// 가짜 메인 스레드를 멈추고, 그 안에서 난 패닉(메인 밖에서 그림 등)을 시험 실패로 — 송신자가 어딘가 남아 끝나지 않으면 5초 뒤 실패(멈춰 있지 않게)
    fn stop(main: Arc<Main>, h: std::thread::JoinHandle<()>) {
        drop(main);
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(h.join().is_ok());
        });
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)), Ok(true), "가짜 메인 스레드가 끝나지 않았거나 패닉");
    }
    use std::sync::{mpsc, Arc, Mutex};

    /// 그리기는 메인 스레드에서만 — 다른 스레드에서 그리면(트레이 setter) 메인 스레드를 기다리게 된다
    fn painter(main: &Arc<Main>, log: &Arc<Mutex<Vec<Look>>>) -> impl FnOnce(&Look, Option<&Look>) -> bool + Send + 'static {
        let (id, log) = (main.id, log.clone());
        move |want, _prev| {
            assert_eq!(std::thread::current().id(), id, "메인 스레드 밖에서 그림");
            log.lock().unwrap().push(want.clone());
            true
        }
    }

    /// 교착 재현: 메인 스레드가 동기 명령(mark_read) 안에 있는 동안 수집 스레드가 트레이를 바꾸고, 이어서 메인 스레드도 트레이를 바꾼다.
    /// 예전 구조(잠금을 쥔 채 메인 스레드에 그리기를 넘기고 기다림)에서는 수집 스레드가 메인을 기다리고 메인이 잠금을 기다려 둘 다 멈췄다.
    #[test]
    fn update_from_worker_never_waits_for_busy_main_thread() {
        let board: &'static Mutex<Board> = Box::leak(Box::new(Mutex::new(Board::new())));
        let (main, h) = spawn_main();
        let log = Arc::new(Mutex::new(Vec::new()));

        // 1. 메인 스레드를 붙잡는다(동기 명령 실행 중) — 풀어 주면 그 안에서 트레이를 바꾼다(refresh_badges → update_tray)
        let (go_tx, go_rx) = mpsc::channel::<()>();
        let (main_done_tx, main_done_rx) = mpsc::channel::<()>();
        {
            let (m, log) = (main.clone(), log.clone());
            assert!(main.post(Box::new(move || {
                go_rx.recv().unwrap();
                request(board, Some(Counts { attention: 0, active: 0, unread: 0, must: 0, image: 0, auto: 0 }), None, Link::Ok, |t| m.post(t), painter(&m, &log));
                main_done_tx.send(()).unwrap();
            })));
        }

        // 2. 메인이 바쁜 동안 수집 스레드가 트레이를 바꾼다 — 메인을 기다리지 않고 곧바로 끝나야 한다
        let (w_tx, w_rx) = mpsc::channel::<()>();
        {
            let (m, log) = (main.clone(), log.clone());
            std::thread::spawn(move || {
                request(board, Some(Counts { attention: 0, active: 2, unread: 1, must: 0, image: 0, auto: 0 }), None, Link::Ok, |t| m.post(t), painter(&m, &log));
                w_tx.send(()).unwrap();
            });
        }
        w_rx.recv_timeout(Duration::from_secs(5)).expect("수집 스레드가 바쁜 메인 스레드를 기다렸다(교착 경로)");
        assert!(log.lock().unwrap().is_empty(), "메인이 바쁜데 벌써 그렸다");

        // 3. 메인을 풀면 그 안에서도 트레이를 바꿀 수 있어야 한다(잠금을 쥔 채 메인을 기다리는 스레드가 없다)
        go_tx.send(()).unwrap();
        main_done_rx.recv_timeout(Duration::from_secs(5)).expect("메인 스레드가 트레이 잠금을 기다리다 멈췄다");

        // 4. 큐에 걸린 그리기까지 끝나면 마지막으로 그린 모습 = 마지막으로 정한 모습
        let (fin_tx, fin_rx) = mpsc::channel::<()>();
        assert!(main.post(Box::new(move || fin_tx.send(()).unwrap())));
        fin_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        let want = look(Counts { attention: 0, active: 0, unread: 0, must: 0, image: 0, auto: 0 }, Link::Ok);
        assert_eq!(log.lock().unwrap().last(), Some(&want));
        assert_eq!(board.lock().unwrap().shown.as_ref(), Some(&want));
        stop(main, h);
    }

    /// 여러 스레드와 메인 스레드가 마구 바꿔도 멈추지 않고, 끝나면 그려진 모습이 마지막 값으로 모인다(같은 모습은 다시 그리지 않음)
    #[test]
    fn concurrent_updates_converge_without_deadlock() {
        let board: &'static Mutex<Board> = Box::leak(Box::new(Mutex::new(Board::new())));
        let (main, h) = spawn_main();
        let log = Arc::new(Mutex::new(Vec::new()));
        let (done_tx, done_rx) = mpsc::channel::<()>();
        let mut n = 0;
        for w in 0..4i64 {
            let (m, log, done) = (main.clone(), log.clone(), done_tx.clone());
            n += 1;
            std::thread::spawn(move || {
                for i in 0..300i64 {
                    let c = Counts { attention: (i + w) % 2, active: i % 3, unread: i % 5, must: 0, image: 0, auto: 0 };
                    request(board, Some(c), None, if i % 7 == 0 { Link::Down } else { Link::Ok }, |t| m.post(t), painter(&m, &log));
                }
                done.send(()).unwrap();
            });
        }
        // 메인 스레드 안에서도(동기 명령·트레이 메뉴처럼) 같은 동안 바꾼다
        for i in 0..100i64 {
            let (m, log, done) = (main.clone(), log.clone(), done_tx.clone());
            n += 1;
            assert!(main.post(Box::new(move || {
                request(board, Some(Counts { attention: 0, active: i % 2, unread: 0, must: 0, image: 0, auto: 0 }), None, Link::Ok, |t| m.post(t), painter(&m, &log));
                done.send(()).unwrap();
            })));
        }
        for _ in 0..n {
            done_rx.recv_timeout(Duration::from_secs(10)).expect("교착 — 갱신이 끝나지 않았다");
        }
        // 마지막 값 하나를 정하고 큐를 비운다
        let last = Counts { attention: 1, active: 0, unread: 9, must: 0, image: 0, auto: 0 };
        request(board, Some(last), None, Link::Ok, |t| main.post(t), painter(&main, &log));
        let (fin_tx, fin_rx) = mpsc::channel::<()>();
        assert!(main.post(Box::new(move || fin_tx.send(()).unwrap())));
        fin_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        let want = look(last, Link::Ok);
        assert_eq!(log.lock().unwrap().last(), Some(&want));
        // 연달아 같은 모습을 두 번 그리지 않는다
        assert!(log.lock().unwrap().windows(2).all(|w| w[0] != w[1]), "같은 모습을 다시 그림");
        stop(main, h);
    }

    /// 리뷰 지적 재현: 메인 스레드가 W1 을 그리는 동안(잠금 밖) 다른 스레드가 값을 원래 그려져 있던 S0 로 되돌리면, 예전엔 그려진 모습(S0)과
    /// 같아 보여 새 작업을 걸지 않았고 — 이어서 W1 이 그려져 트레이가 W1 에 머물렀다. 그리는 중인 모습과 비교해 다시 걸어야 한다
    #[test]
    fn reverting_to_the_shown_look_while_painting_posts_again() {
        let board: &'static Mutex<Board> = Box::leak(Box::new(Mutex::new(Board::new())));
        let s0 = Counts { attention: 0, active: 0, unread: 0, must: 0, image: 0, auto: 0 };
        let w1 = Counts { attention: 0, active: 1, unread: 0, must: 0, image: 0, auto: 0 };
        lock(board).painted(look(s0, Link::Ok)); // 트레이를 처음 만들 때 그린 모습
        let queue: Arc<Mutex<Vec<Task>>> = Arc::new(Mutex::new(Vec::new()));
        let posted_again = Arc::new(Mutex::new(None::<bool>));
        let log = Arc::new(Mutex::new(Vec::<Look>::new()));
        let (q, pa, lg) = (queue.clone(), posted_again.clone(), log.clone());
        // 1) 작업 시작 — W1 을 그릴 작업이 메인 큐에 걸린다
        request(board, Some(w1), None, Link::Ok, |t| { q.lock().unwrap().push(t); true }, move |want, _| {
            // 2) 메인 스레드가 W1 을 그리는 중에 다른 스레드가 S0 으로 되돌린다(이 갱신이 새 작업을 걸어야 하나)
            *pa.lock().unwrap() = Some(lock(board).wish(Some(s0), None, Link::Ok));
            lg.lock().unwrap().push(want.clone());
            true
        });
        let task = queue.lock().unwrap().pop().expect("W1 작업");
        task();
        assert_eq!(*posted_again.lock().unwrap(), Some(true), "그리는 중에 되돌린 값을 다시 그릴 작업이 걸리지 않았다 — 트레이가 W1 에 머문다");
        // 3) 다시 건 작업이 돌면 S0 으로 돌아온다
        let lg = log.clone();
        flush(board, move |want, _| { lg.lock().unwrap().push(want.clone()); true });
        assert_eq!(log.lock().unwrap().as_slice(), &[look(w1, Link::Ok), look(s0, Link::Ok)]);
        assert_eq!(board.lock().unwrap().shown, Some(look(s0, Link::Ok)), "마지막으로 정한 모습");
        // 4) 그리는 중에 **같은** 값을 다시 정하면 새 작업을 걸지 않는다(같은 모습을 두 번 그리지 않음)
        let pa2 = Arc::new(Mutex::new(None::<bool>));
        let p = pa2.clone();
        assert!(lock(board).wish(Some(w1), None, Link::Ok));
        flush(board, move |_, _| { *p.lock().unwrap() = Some(lock(board).wish(Some(w1), None, Link::Ok)); true });
        assert_eq!(*pa2.lock().unwrap(), Some(false));
        // 5) 그리기가 실패하면(트레이가 아직 없음) 그리는 중 표시가 남지 않아 다음 갱신이 다시 건다
        assert!(lock(board).wish(Some(s0), None, Link::Ok));
        flush(board, |_, _| false);
        assert!(lock(board).wish(Some(s0), None, Link::Ok), "실패한 그리기 뒤에 같은 값으로 다시 걸지 못한다");
    }

    /// 메인 스레드 큐가 닫혀 그리기를 못 걸면(앱 종료 중) 다음 갱신이 다시 걸 수 있다 — "걸어 둠" 표시가 남아 영영 안 그리는 일이 없게
    #[test]
    fn failed_post_does_not_wedge_later_updates() {
        let board: &'static Mutex<Board> = Box::leak(Box::new(Mutex::new(Board::new())));
        let c = Counts { attention: 0, active: 1, unread: 0, must: 0, image: 0, auto: 0 };
        request(board, Some(c), None, Link::Ok, |_t| false, |_, _| true);
        let painted = Arc::new(Mutex::new(0));
        let p = painted.clone();
        request(board, Some(c), None, Link::Ok, |t| { t(); true }, move |_, _| { *p.lock().unwrap() += 1; true });
        assert_eq!(*painted.lock().unwrap(), 1);
        // 그린 뒤 같은 값이면 다시 걸지 않는다
        let p = painted.clone();
        request(board, None, None, Link::Ok, |t| { t(); true }, move |_, _| { *p.lock().unwrap() += 1; true });
        assert_eq!(*painted.lock().unwrap(), 1);
    }

    /// 여덟 장 모두 풀리고 크기가 맞으며, macOS 판은 템플릿 규칙(검정 + 알파만)을 지킨다 — 색이 섞이면 다크 메뉴 막대에서 검게 남는다
    #[test]
    fn tray_images_decode_and_mac_set_is_template() {
        for s in ALL {
            for mac in [true, false] {
                let img = tauri::image::Image::from_bytes(bytes_for(s, mac)).unwrap_or_else(|e| panic!("{s:?} mac={mac}: {e}"));
                let side = if mac { 44 } else { 32 };
                assert_eq!((img.width(), img.height()), (side, side), "{s:?} mac={mac}");
                let px = img.rgba();
                let opaque = px.chunks(4).filter(|p| p[3] > 0).count();
                assert!(opaque > 20, "{s:?} mac={mac}: 거의 빈 그림");
                if mac {
                    assert!(px.chunks(4).all(|p| p[3] == 0 || (p[0] == 0 && p[1] == 0 && p[2] == 0)), "{s:?}: 템플릿은 검정 + 알파만");
                }
            }
        }
        // 상태마다 그림이 다르다(같은 파일을 두 번 넣지 않았다)
        for mac in [true, false] {
            for (i, a) in ALL.iter().enumerate() {
                for b in &ALL[i + 1..] {
                    assert_ne!(bytes_for(*a, mac), bytes_for(*b, mac), "{a:?} = {b:?} (mac={mac})");
                }
            }
        }
    }
}
