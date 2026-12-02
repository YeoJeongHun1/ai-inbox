//! 중계 연결 스레드 — 코노티 중계에 방을 열고, 들어온 폰마다 Noise 통로를 맺어 RPC 에 답한다.
//! 사건 채널 하나에서 기다린다(중계 프레임·직접 통로 프레임·공유 상태 바뀜 — 설계 §7-2). 예전의 블로킹 웹소켓
//! 0.5초 읽기 제한 폴링은 없고, 틈틈이 페어링 허용·변경 알림·푸시를 처리하는 것은 예전과 같다.
//! 직접 연결(빌드 기능 `p2p` + 설정, 기본 꺼짐 — `p2p::p2p_enabled`)은 그 기기의 중계 통로 안에서 신호를 주고받고,
//! 열린 직접 통로도 같은 `Chan` 표(번호 대역 `1<<40` 위)로 다룬다. 옛 폰(caps 없음)이 보는 것은 바이트 그대로다.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use rusqlite::{params, Connection};
use serde_json::{json, Value};
// 아래 시험(실제 dev 중계 왕복 — 기능 dev-server 구성에서만)이 `use super::*` 로 쓴다
#[cfg(all(test, feature = "dev-server"))]
use std::net::TcpStream;
#[cfg(all(test, feature = "dev-server"))]
use tungstenite::{stream::MaybeTlsStream, Message};

use super::approve::{self, Purpose};
use super::clock::{jitter_by, uniform_by, Clock, Dice, OsDice, Stamp, SystemClock, JITTER_PCT};
use super::crypto::{self, Responder, Session, MODE_CONNECT, MODE_PAIR};
use super::grants;
use super::p2p::{self, Caps, Origin};
use super::transport::{frame_close, frame_d, frame_host, frame_host_env, frame_ping, is_direct, CloseWhy, Cut, DirectMeta, FrameTx, Inbound, Path, RelayConn, RelaySink, TxError, XidCache, SEND_FAIL};
use super::{b64, device, hex, host, random, rpc, unb64, unhex, Identity, Pending, Shared, APPROVAL_TTL};
use crate::{db, time};

const PING_EVERY: Duration = Duration::from_secs(25);
const SILENCE_LIMIT: Duration = Duration::from_secs(75);
const PUSH_GAP: Duration = Duration::from_secs(20);
/// "바뀜" 알림 간격 — 폰은 알림마다 목록·대화를 다시 받는다. 너무 잦으면 큰 대화에서 중계의 분당 전송 예산을 넘겨
/// 방이 끊긴다(2026-09-24 코노티 보안 재점검) → 3초에 한 번.
const CHANGED_GAP: Duration = Duration::from_millis(3000);
const RPC_PER_10S: u32 = 200;
/// 중계가 PC 연결에 거는 한도(60초에 600프레임·48MiB — 서버 `relay/hub.py`)의 3/4.
/// 최근 60초에 이만큼 보냈으면 큰 사진(`att_get`)은 잠깐 미룬다 — 한도를 넘으면 중계가 PC 를 끊어 폰이 전부 끊긴다.
const OUT_WINDOW: Duration = Duration::from_secs(60);
const OUT_FRAMES_SOFT: usize = 450;
const OUT_BYTES_SOFT: usize = 36 * 1024 * 1024;
/// 중계 송신 대기열이 설정값을 넘었을 때 새 요청에 돌려주는 문구(코드 `busy` — 옛 폰도 아는 코드, `att_get` 과 같은 뜻)
const RELAY_BUSY_MSG: &str = "PC 가 보내는 중인 것이 많아요. 잠시 뒤 다시 시도해 주세요";

pub struct Hooks {
    /// 새 기기가 연결을 청함(이름, 확인 코드) — 화면에 허용 창을 띄운다
    pub on_pair_request: Box<dyn Fn(&str, &str) + Send>,
    /// 폰이 읽음 표시·답 보내기로 무언가를 바꿈(세션들) — 화면·배지를 새로 고친다
    pub on_local_change: Box<dyn Fn(Vec<String>) + Send>,
}

enum Chan {
    Await { since: Instant },
    /// 직접 통로가 열리고 첫 Noise 메시지를 기다림 — 그 시도를 연 기기(pid)의 연결 모드(0x02)만, 페어링(0x01)은 거절
    /// lan_pair: 선택된 후보쌍이 양쪽 host(같은 네트워크 배지) — 확인 못 하면 false("직접")
    DirectAwait { since: Instant, meta: DirectMeta, lan_pair: bool },
    /// bound: 묶인 제안(방법 C — mode 0x01 의 pid 가 제안 번호)으로 맺은 통로. 허용 창 없이 허가증·승인 기기 권한으로 들인다
    Pairing { sess: Session, remote: [u8; 32], hello: Option<(i64, Value)>, since: Instant, sas: String, bound: Option<approve::BoundOffer> },
    /// confirmed: 첫 전송 메시지를 풀어 봤다(= 상대가 psk·키를 실제로 가짐). 그 전에는 온라인으로 세지 않는다
    /// greeted: 이 통로에서 hello 가 통과했다(계정 대조) — 그 전에는 다른 요청을 받지 않는다
    /// opened: 통로가 열린 때 — hello 없이 30초가 지나면 닫는다(폰 자리 점거 방지)
    /// link: 이 통로의 경로·능력(옛 폰은 중계·caps 없음)
    Ready { sess: Session, pid: String, window: Instant, calls: u32, confirmed: bool, greeted: bool, opened: Instant, link: Link },
}

/// 통로의 경로와 상대 능력
#[derive(Clone, Debug)]
struct Link {
    path: Path,
    /// hello 의 `caps` — None 이면 보내지 않은 클라이언트(옛 폰): 응답에 새 필드를 싣지 않는다
    caps: Option<Caps>,
    /// 직접 통로: 이 통로를 연 시도의 `p2p_sid`(1회용)
    sid: Option<String>,
    /// 직접 통로: offer 가 온 중계 통로
    relay_ch: i64,
    /// 봉인 조각 크기(중계 = 60,000 · 직접 통로에서 상대 한도가 작으면 16,000)
    chunk: usize,
    /// 조각 여러 개로 오는 요청을 받는 중(직접 통로의 살아 있음 알림 — [`ALIVE_EVERY`])
    rx: RxProgress,
}

/// 조각 여러 개로 오는 요청 하나의 받는 상태 — 다 받으면 처음으로
#[derive(Clone, Debug, Default)]
struct RxProgress {
    /// 첫 조각을 받은 때
    since: Option<Instant>,
    /// 받은 조각 수(마지막 조각 빼고)
    parts: u32,
    /// 마지막으로 보낸 살아 있음 알림
    alive_at: Option<Instant>,
    /// 이 요청을 받는 동안 보낸 살아 있음 알림 수
    alive_sent: u32,
}

/// 직접 통로로 큰 요청(사진 첨부 등 — 조각 여러 개)을 받는 동안 폰에 보내는 살아 있음 알림의 간격. 폰은 직접 통로에서 요청을 보낸 뒤
/// 2초 동안 아무것도 못 받으면 ping 을 보내고 1.5초 안에 답이 없으면 직접 통로를 버린다(중계로 돌아가고 첨부는 `relay_attachment_blocked` 로 실패).
/// 그런데 그 ping 은 순서 보장 채널에서 업로드 조각 뒤에 줄을 서 업로드가 끝난 뒤에야 PC 에 닿는다 — 3.5초 넘게 걸리는 업로드는 늘 끊겼다.
/// 폰은 직접 통로로 온 완결된 메시지를 받으면 수신으로 세고 기다리던 ping 도 지운다(`p2p_` 로 시작하는 알림은 화면에 넘기지 않는다, RELAY.md §8-4)
const ALIVE_EVERY: Duration = Duration::from_millis(700);
const ALIVE_MSG: &str = r#"{"ev":"p2p_alive"}"#;
/// 이보다 오래 걸린 큰 요청은 진단 기록에 조각 수·시간만 남긴다(내용·이름 없음)
const SLOW_RX_LOG: Duration = Duration::from_secs(1);

impl Link {
    fn relay() -> Link {
        Link { path: Path::Relay, caps: None, sid: None, relay_ch: 0, chunk: crypto::CHUNK, rx: RxProgress::default() }
    }
    fn direct(m: &DirectMeta, lan_pair: bool) -> Link {
        Link { path: Path::Direct { lan: lan_pair }, caps: None, sid: Some(m.sid.clone()), relay_ch: m.relay_ch, chunk: m.chunk, rx: RxProgress::default() }
    }
    fn caps(&self) -> Caps {
        self.caps.unwrap_or_default()
    }
}

/// 열린 직접 통로의 송신 쪽
struct DirectEntry {
    tx: Arc<dyn FrameTx>,
    pid: String,
    /// 마지막으로 무엇이든(ping 포함) 받은 때 — 30초 넘으면 닫는다(R12)
    last_rx: Instant,
    /// 열 때의 권한(답·예약·관리) — 내려가면 닫는다(R6)
    level: Option<(bool, bool, bool)>,
}

const AWAIT_LIMIT: Duration = Duration::from_secs(10);
/// 쉬는 동안 둘러보는 간격 — 깨우지 않고 바뀌는 공유 값(페어링 허용 결정·설정 바뀜)을 예전과 같은 간격으로 본다.
/// 프레임(중계·직접)과 `Shared::wake` 는 기다리지 않고 바로 처리한다.
const IDLE_TICK: Duration = Duration::from_millis(500);
/// 열린 통로의 기기 재확인 간격(R3 허가증 16분 · 보류 · 계정 기기 접속 끔 — `grants::must_close`). 보류·해제는 `dropped` 로 곧바로 온다
const ACCOUNT_TICK: Duration = Duration::from_secs(1);

pub fn desktop_name() -> String {
    // 시험(시뮬레이터 촬영)에서만 — 실제 컴퓨터 이름이 화면·영상에 나오지 않게
    if cfg!(test) {
        if let Ok(n) = std::env::var("AI_INBOX_SIM_NAME") {
            return super::clean_name(&n);
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Ok(o) = std::process::Command::new("scutil").args(["--get", "ComputerName"]).output() {
            let n = String::from_utf8_lossy(&o.stdout).trim().to_string();
            if !n.is_empty() {
                return super::clean_name(&n);
            }
        }
    }
    std::env::var("COMPUTERNAME").map(|n| super::clean_name(&n)).unwrap_or_else(|_| "PC".into())
}

/// 중계가 이 버전을 더 받지 않는다 — 폰 연결만 멈추고 업데이트를 권한다(뒤에 최소 버전)
const UPGRADE: &str = "upgrade:";

/// 서버 원인으로 끊긴 뒤 **첫** 다시 붙기 기다림의 범위(고르게). 서버가 재시작하면 모든 PC 가 한꺼번에 끊기고, 다시 붙을 때마다
/// 환경 토큰도 받는다 — 서버가 몰린 재연결을 감당하기 쉽게 ±20%(0.8~1.2초)보다 넓게 흩는다. 이 PC 쪽 원인이면 흩지 않는다([`first_redial_spread`]).
/// 그다음부터는 2·4·8·16·30초 ±20%
pub const REDIAL_FIRST: (Duration, Duration) = (Duration::from_secs(1), Duration::from_secs(10));

/// 다시 붙기 전 기다림. `spread` = 서버 원인으로 끊겨 첫 다시 붙기를 흩는다([`first_redial_spread`] — 자동 다시 묶기·설정 바뀜은 정상 끝이라 아님).
/// 사람이 건 다시 붙기(켜기·서버 바꾸기·계정 연결·끊기 — `kick`)는 연결 스레드가 이 기다림을 곧바로 끊는다(지연 없음)
pub(crate) fn redial_wait(backoff: u64, wait_more: u64, spread: bool, dice: &dyn Dice) -> Duration {
    if spread && backoff <= 1 && wait_more == 0 {
        return uniform_by(REDIAL_FIRST.0, REDIAL_FIRST.1, dice);
    }
    jitter_by(Duration::from_secs(backoff.max(wait_more)), JITTER_PCT, dice)
}

/// 깨어난 뒤 이만큼(깨어 있는 시간) 안에 끊긴 것은 잠자기 탓으로 본다 — 깨어난 직후 곧바로 끊기거나, 무응답 한도(75초)가 차서 끊긴다
pub const WAKE_WINDOW: Duration = Duration::from_secs(90);

/// 첫 다시 붙기를 흩을지와 그 사유(진단 기록용). **서버가 끊었거나 서버 오류**(bye · 닫기 프레임 · 닫기 절차 없는 끊김 · HTTP 오류 응답 ·
/// 연결 거부)일 때만 1~10초 고르게 흩는다 — 서버가 재시작하면 모든 PC 가 한꺼번에 끊긴다. **이 PC 쪽 원인**(잠자기에서 깨어남 · 망 바뀜·끊김 ·
/// 보내기 실패 · 소켓 리셋 · 주소 찾기 실패)은 1초 ±20% 그대로 — 노트북을 연 직후 몇 초씩 늦지 않게. 어느 쪽인지 모르면(무응답 · 시간 초과 ·
/// 형식 오류) 서버 쪽으로 보고 흩는다(보수적 — 몰림을 막는 쪽)
pub(crate) fn first_redial_spread(cut: Option<Cut>, woke: bool) -> (bool, &'static str) {
    use std::io::ErrorKind as K;
    if woke {
        return (false, "잠자기에서 깨어난 직후(이 PC) — 곧바로");
    }
    match cut {
        Some(Cut::Bye) => (true, "서버가 끝냄(bye) — 흩음"),
        Some(Cut::CloseFrame) => (true, "서버가 닫음 — 흩음"),
        Some(Cut::PeerClosed) => (true, "서버가 닫기 절차 없이 끊음 — 흩음"),
        Some(Cut::Http(_)) => (true, "서버 오류 응답 — 흩음"),
        Some(Cut::Io(K::ConnectionRefused)) => (true, "서버가 연결을 받지 않음 — 흩음"),
        // 이 PC 가 끊었지만 원인은 서버(처리 속도보다 빨리 보냄) — 곧바로 다시 붙으면 같은 일이 되풀이되기 쉽다
        Some(Cut::Flood) => (true, "서버가 받기 대기열을 넘치게 보냄 — 흩음"),
        // 리셋·끊긴 파이프는 잠자기·망 바뀜 뒤 보낸 첫 패킷에 서버가 연결을 모른다고 답할 때 온다(재시작한 서버는 대개 닫기 프레임·EOF)
        Some(Cut::Io(
            K::ConnectionReset | K::ConnectionAborted | K::BrokenPipe | K::NotConnected | K::NetworkUnreachable | K::NetworkDown | K::HostUnreachable | K::AddrNotAvailable,
        )) => (false, "이 PC 쪽 소켓·망 오류 — 곧바로"),
        Some(Cut::SendFailed) => (false, "보내기 실패(이 PC) — 곧바로"),
        Some(Cut::Dns) => (false, "주소 찾기 실패(이 PC 의 망) — 곧바로"),
        Some(Cut::Io(_)) | Some(Cut::Unknown) | None => (true, "원인 모름(무응답·시간 초과 등) — 보수적으로 흩음"),
    }
}

/// 이번 중계 연결이 왜 끊겼나 — 첫 다시 붙기를 흩을지 정하는 재료. 연결마다 새로
#[derive(Default)]
pub(crate) struct Watch {
    /// 마지막으로 루프를 돈 때(잠자기 감지)
    tick: Option<Stamp>,
    /// 잠자기에서 깨어난 것을 본 때(깨어 있는 시계 ms)
    woke_at: Option<i64>,
    /// 끊김 신호
    pub(crate) cut: Option<Cut>,
}

impl Watch {
    /// 루프가 한 번 돌 때마다(사건을 처리하기 **전에**) — 지난번 뒤로 잠잤으면 깨어난 때를 적는다
    pub(crate) fn beat(&mut self, c: &dyn Clock) {
        if self.tick.is_some_and(|t| t.woke(c)) {
            self.woke_at = Some(c.awake_ms());
        }
        self.tick = Some(Stamp::now(c));
    }

    /// 깨어난 지 [`WAKE_WINDOW`](깨어 있는 시간) 안인가
    pub(crate) fn woke_recently(&self, c: &dyn Clock) -> bool {
        self.woke_at.is_some_and(|w| c.awake_ms() - w < WAKE_WINDOW.as_millis() as i64)
    }
}

/// 다음 연결이 자동 다시 붙기인가 — 사람이 깨우지(`kick`) 않았으면 자동(끊긴 뒤 다시 붙기 — 원인과 무관 · 자동 다시 묶기 · 서버 신호 `env_reactivated`).
/// 자동으로 묶이면 첫 권한 미러를 흩는다(`Shared::mirror_bound`)
pub(crate) fn redial_is_auto(shared: &Shared) -> bool {
    !shared.kick.load(Ordering::SeqCst)
}

pub fn spawn(shared: Arc<Shared>, db_path: PathBuf, hooks: Hooks, version: String) {
    std::thread::Builder::new()
        .name("relay".into())
        .spawn(move || {
            let Ok(conn) = db::open(&db_path) else { return };
            let name = desktop_name();
            let mut backoff = 1u64;
            // 이번 연결이 자동 다시 붙기인가(끊긴 뒤·자동 다시 묶기·서버 신호 `env_reactivated` 뒤) — 앱 시작·사람이 건 다시 붙기(`kick`)는 아니다.
            // 계정에 묶인 뒤 첫 권한 미러를 흩을지 정하는 데만 쓴다(`Shared::mirror_bound`)
            let mut auto = false;
            // 폰 연결이 켜져 있는 동안 macOS App Nap 을 막는다 — 화면이 꺼지거나 잠겨 창이 가려지면 재워져 ping·응답이 늦어지고 끊긴다(awake.rs)
            let mut nap = super::awake::Keeper::default();
            loop {
                shared.kick.store(false, Ordering::SeqCst);
                let on = super::wanted(&conn);
                if let Some(line) = nap.set(on) {
                    diag(line);
                }
                if !on {
                    set_status(&shared, "off", None, 0);
                    std::thread::sleep(Duration::from_secs(1));
                    backoff = 1;
                    auto = false;
                    continue;
                }
                let env = super::env_of(&conn);
                let id = match shared.identity() {
                    Ok(i) => i,
                    Err(e) => {
                        set_status(&shared, "error", Some(e), 0);
                        std::thread::sleep(Duration::from_secs(15));
                        continue;
                    }
                };
                set_status(&shared, "connecting", None, 0);
                shared.set_redial_auto(auto);
                let mut run = Runner { shared: &shared, conn: &conn, hooks: &hooks, host: host(&env), env: env.clone(), name: &name, version: &version, id, chans: HashMap::new(), closing: Vec::new(), sent: VecDeque::new(), watch: Watch::default() };
                let started = Instant::now();
                let mut wait_more = 0u64;
                let mut spread = false;
                match run.session() {
                    Ok(()) => backoff = 1,
                    Err(e) if e.starts_with(UPGRADE) => {
                        let min = &e[UPGRADE.len()..];
                        let need = if min.is_empty() { "새 버전".to_string() } else { format!("{min} 이상") };
                        set_status(&shared, "upgrade", Some(format!("폰 연결을 계속 쓰려면 Conoti AI 를 {need}으로 업데이트해야 합니다")), 0);
                        // 서버 설정이 바뀔 수도 있으니 가끔 다시 본다(설정을 바꾸면 바로)
                        wait_more = 600;
                    }
                    Err(e) => {
                        if started.elapsed() > Duration::from_secs(60) {
                            backoff = 1;
                        }
                        // 서버 원인일 때만 첫 다시 붙기를 흩는다 — 잠자기 복귀·망 바뀜 같은 이 PC 쪽 원인은 곧바로
                        let (s, why) = first_redial_spread(run.watch.cut, run.watch.woke_recently(&SystemClock));
                        spread = s;
                        diag(&format!("중계 연결 끊김({why}): {e}")); // 사유를 앞에 — 진단 기록은 한 줄 200자에서 자른다
                        set_status(&shared, "error", Some(e), 0);
                    }
                }
                // 다시 붙기 전 기다림(설정을 바꿨으면 바로) — 서버가 재시작해 모든 PC 가 끊겨도 같은 순간에 다시 붙지 않게 흩는다(±20% ·
                // 서버 원인 첫 번째는 1~10초 고르게 — `redial_wait`). 다시 붙을 때마다 환경 토큰도 받으므로 서버에 한꺼번에 몰리지 않게
                let until = Instant::now() + redial_wait(backoff, wait_more, spread, &OsDice);
                while Instant::now() < until && !shared.kick.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(200));
                }
                // 사람이 깨웠으면(켜기·서버 바꾸기·계정 연결·끊기 — kick) 다음 연결은 사람 몫, 아니면 자동 다시 붙기
                auto = redial_is_auto(&shared);
                backoff = (backoff * 2).min(30);
            }
        })
        .expect("relay thread");
}

/// 중계 진단 기록 — 데이터 폴더 `relay.log`(본인만 읽기). **내용은 적지 않는다**: 시각·통로·요청 이름·오류 코드/종류만.
/// 폰에서 "올리는 중"에 멈췄는데 PC 에 기록이 없던 일(09-25)을 다음에는 볼 수 있게. 256KB 를 넘으면 뒤쪽 절반만 남긴다.
pub(crate) fn diag(line: &str) {
    use std::io::Write;
    if cfg!(test) {
        return; // 시험이 실제 데이터 폴더에 쓰지 않게
    }
    let path = crate::paths::data_dir().join("relay.log");
    if let Ok(meta) = std::fs::metadata(&path) {
        if meta.len() > 256 * 1024 {
            if let Ok(old) = std::fs::read(&path) {
                let keep = &old[old.len() / 2..];
                let start = keep.iter().position(|b| *b == b'\n').map(|i| i + 1).unwrap_or(0);
                let _ = std::fs::write(&path, &keep[start..]);
            }
        }
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        crate::paths::make_private_file(&path);
        // 한 줄·200자 — 오류 문구에 섞인 줄바꿈으로 가짜 줄을 끼우거나 파일을 불리지 못하게
        let clean: String = line.chars().map(|c| if c.is_control() { ' ' } else { c }).take(200).collect();
        let _ = writeln!(f, "{} {clean}", time::now_iso());
    }
}

fn set_status(shared: &Shared, state: &str, error: Option<String>, phones: usize) {
    let mut s = shared.status.lock().unwrap_or_else(|e| e.into_inner());
    if s.state != state {
        s.since = Some(time::now_iso());
    }
    // 끊김 유예는 정상에서 벗어난 이 순간부터 — 붙는 중·오류를 오가는 동안은 처음 벗어난 시각을 지킨다(단조 시각이라 벽시계·수집 틱과 무관)
    if crate::tray::link_ok(state) {
        s.down_since = None;
    } else if s.down_since.is_none() {
        s.down_since = Some(Instant::now());
    }
    s.state = state.to_string();
    if state != "error" || error.is_some() {
        s.error = error;
    }
    s.phones_online = phones;
}

struct Runner<'a> {
    shared: &'a Shared,
    conn: &'a Connection,
    hooks: &'a Hooks,
    host: &'static str,
    env: String,
    name: &'a str,
    version: &'a str,
    id: Identity,
    chans: HashMap<i64, Chan>,
    /// 최근 60초에 보낸 프레임(보낸 때, 바이트) — [OUT_FRAMES_SOFT]
    sent: VecDeque<(Instant, usize)>,
    /// 답을 보낸 뒤 닫을 통로
    closing: Vec<i64>,
    /// 이번 연결이 왜 끊겼나(첫 다시 붙기를 흩을지)
    watch: Watch,
}

impl<'a> Runner<'a> {
    fn session(&mut self) -> Result<(), String> {
        // 계정에 등록한 PC 는 붙기 **전에** 환경 토큰을 받아 둔다(연결 뒤 10초 안에 host 를 보내야 한다). 못 받으면 v1 host
        if let Some(a) = self.shared.account() {
            a.prepare_host_auth(self.shared, self.conn);
        }
        let (tx, rx) = mpsc::channel();
        let relay = RelayConn::connect(self.host, tx.clone()).map_err(|(e, cut)| {
            self.watch.cut = Some(cut);
            e
        })?;
        self.session_with(Box::new(relay), tx, rx)
    }

    /// 중계 연결 하나 동안. 끝나면 직접 통로·시도를 모두 닫는다(중계가 다시 붙으면 클라이언트가 새로 승격한다).
    fn session_with(&mut self, mut relay: Box<dyn RelaySink>, tx: mpsc::Sender<Inbound>, rx: mpsc::Receiver<Inbound>) -> Result<(), String> {
        self.shared.set_inbound(Some(tx));
        let mut direct: HashMap<i64, DirectEntry> = HashMap::new();
        let r = self.run_loop(&mut *relay, &rx, &mut direct);
        if let (Err(e), None) = (&r, self.watch.cut) {
            // 보내기가 먼저 실패했다 — 연결 작업이 남긴 끊김 신호가 있으면 그것(소켓이 먼저 끊겼다), 없으면 보내기 실패
            let down = std::iter::from_fn(|| rx.try_recv().ok()).find_map(|m| match m {
                Inbound::RelayDown(_, cut) => Some(cut),
                _ => None,
            });
            self.watch.cut = down.or_else(|| e.starts_with(SEND_FAIL).then_some(Cut::SendFailed));
        }
        self.shared.set_inbound(None);
        // 연결이 끝났다 — 세션 스킬의 화면 옮기기가 "폰 연결 없음"으로 답하게(남은 알림은 버린다)
        self.shared.set_phones(HashMap::new());
        let _ = self.shared.take_focus();
        self.end_direct(&mut direct);
        if r.is_ok() {
            // 설정이 바뀌어 다시 붙는 길에서만 닫기 프레임(예전과 같다 — 오류로 끝나면 그냥 끊는다)
            relay.close();
        }
        r
    }

    fn run_loop(&mut self, relay: &mut dyn RelaySink, rx: &mpsc::Receiver<Inbound>, direct: &mut HashMap<i64, DirectEntry>) -> Result<(), String> {
        // app: 중계가 옛 버전을 받지 않을 때(bye: upgrade) 판단하는 데 쓴다 — 내용과 무관한 앱 버전뿐.
        // 계정에 등록한 PC 만 env_auth·links 를 더한다(계약 §4) — 계정이 없으면 0.10.1 과 같은 바이트
        let host = match self.shared.account().and_then(|a| a.take_host_auth()) {
            Some(auth) => frame_host_env(&b64(&self.id.secret), self.version, &auth.token, auth.links),
            None => frame_host(&b64(&self.id.secret), self.version),
        };
        relay.send_text(host)?;
        if let Ok(mut n) = self.shared.net.lock() {
            n.server = Default::default();
            n.env_hold = None;
        }
        let mut last_rx = Instant::now();
        let mut last_ping = Instant::now();
        let mut last_direct_tick = Instant::now();
        let mut last_account_tick = Instant::now();
        let mut ready = false;
        let mut seen_changed = self.shared.changed.load(Ordering::SeqCst);
        let mut sent_changed_at = Instant::now() - CHANGED_GAP;
        let mut seen_finished = self.shared.finished.load(Ordering::SeqCst);
        let mut seen_sched = self.shared.sched_alert.load(Ordering::SeqCst);
        let mut seen_img = self.shared.img_alert.load(Ordering::SeqCst);
        let mut img_kinds: Vec<&'static str> = Vec::new();
        let mut img_push = super::img_rpc::PushGate::default();
        let mut seen_dlg = self.shared.dlg_alert.load(Ordering::SeqCst);
        let mut dlg_kinds: Vec<&'static str> = Vec::new();
        let mut dlg_push = super::dlg_rpc::PushGate::default();
        let mut seen_perm = self.shared.perm_alert.load(Ordering::SeqCst);
        let mut perm_kinds: Vec<&'static str> = Vec::new();
        // 허용 확인 푸시의 간격·하루 상한 — 이미지와 같은 규칙, 따로 센다
        let mut perm_push = super::img_rpc::PushGate::default();
        let mut push_kinds: Vec<&'static str> = Vec::new();
        let mut push_due = false;
        let mut last_push = Instant::now() - PUSH_GAP;
        let mut published_phones: HashMap<String, bool> = HashMap::new();
        self.shared.set_phones(HashMap::new());
        // 중계 송신 대기열 상한(설정값) — 넘으면 보내기가 빠질 때까지 기다린다(0.10.1 블로킹 쓰기와 같은 역압)
        relay.set_queue_max(p2p::relay_queue_limits(self.conn).1);
        loop {
            if self.shared.kick.load(Ordering::SeqCst) || !super::enabled(self.conn) || super::env_of(self.conn) != self.env {
                return Ok(());
            }
            let got = rx.recv_timeout(IDLE_TICK);
            // 잠자기 감지는 사건을 처리하기 전에 — 깨어나자마자 끊김이 먼저 와도 잠자기 탓으로 안다
            self.watch.beat(&SystemClock);
            match got {
                Ok(Inbound::RelayText(t)) => {
                    last_rx = Instant::now();
                    let v: Value = serde_json::from_str(&t).map_err(|_| "서버 프레임 형식 오류".to_string())?;
                    match v["t"].as_str().unwrap_or("") {
                        "ready" => {
                            ready = true;
                            self.on_ready(&v, relay, direct)?;
                            set_status(self.shared, "online", None, self.phones());
                        }
                        "open" => {
                            if let Some(ch) = v["ch"].as_i64() {
                                self.chans.insert(ch, Chan::Await { since: Instant::now() });
                                // 계정 경로(`join v2`)로 열린 통로 — 기기 출처와 무관하게 텍스트 전용(낮추기 신호로만, R16)
                                if let Ok(mut n) = self.shared.net.lock() {
                                    if v["via"].as_str() == Some("env") {
                                        n.env_chans.insert(ch);
                                    } else {
                                        n.env_chans.remove(&ch);
                                    }
                                }
                            }
                        }
                        "close" => {
                            if let Some(ch) = v["ch"].as_i64() {
                                diag(&format!("ch={ch} 폰이 닫음"));
                                self.remove_chan(ch);
                                set_status(self.shared, "online", None, self.phones());
                            }
                        }
                        "d" => {
                            let (Some(ch), Some(d)) = (v["ch"].as_i64(), v["d"].as_str()) else { continue };
                            // 송신 대기열이 설정값을 넘었으면 새 요청은 `busy`(`on_data` 가 본다)
                            if let Ok(mut n) = self.shared.net.lock() {
                                n.relay_backlog = relay.backlog();
                            }
                            let out = match unb64(d) {
                                Some(bytes) => self.on_data(ch, &bytes),
                                None => Err("형식".into()),
                            };
                            match out {
                                Ok(frames) => {
                                    for f in frames {
                                        self.send_d(relay, ch, &f)?;
                                    }
                                    for c in std::mem::take(&mut self.closing) {
                                        self.close_chan(relay, direct, c, CloseWhy::Bye)?;
                                    }
                                }
                                Err(e) => {
                                    diag(&format!("ch={ch} 통로 오류로 닫음: {e}"));
                                    self.remove_chan(ch);
                                    relay.send_text(frame_close(ch))?;
                                }
                            }
                            set_status(self.shared, "online", None, self.phones());
                        }
                        // 서버 힌트(env 묶인 host 에만 온다 — 계약 §4). 직접 연결 끄기만 여기서 쓰고 나머지는 권한·계정 연결 쪽 몫
                        "note" => self.on_note(&v, relay, direct)?,
                        "pong" => {}
                        "bye" if v["code"].as_str() == Some("upgrade") => {
                            return Err(format!("{UPGRADE}{}", v["min"].as_str().unwrap_or("")));
                        }
                        "bye" => {
                            if v["code"].as_str() == Some("replaced") {
                                // 같은 환경의 다른 host 가 붙었다(복제본일 수 있다) — 계정 PC 만 알린다
                                if let Some(a) = self.shared.account() {
                                    a.on_replaced(self.shared);
                                }
                            }
                            self.watch.cut = Some(Cut::Bye);
                            return Err(format!("중계가 연결을 끝냄: {}", v["code"].as_str().unwrap_or("?")));
                        }
                        _ => {}
                    }
                }
                Ok(Inbound::RelayDown(e, cut)) => {
                    self.watch.cut = Some(cut);
                    return Err(e);
                }
                Ok(Inbound::Opened { key, tx, meta }) => self.on_direct_open(key, tx, meta, direct),
                Ok(Inbound::Frame { key, bytes }) => self.on_direct_frame(relay, direct, key, &bytes)?,
                Ok(Inbound::Closed { key, why }) => {
                    if direct.remove(&key).is_some() {
                        diag(&format!("직접 통로 닫힘: {}", why.as_str()));
                    }
                    self.remove_chan(key);
                }
                Ok(Inbound::Signal { relay_ch, pid, msg }) => self.on_signal(relay, relay_ch, &pid, &msg)?,
                Ok(Inbound::AttemptEnded { sid }) => {
                    if let Ok(mut n) = self.shared.net.lock() {
                        n.adm.release(&sid);
                        if let Some(a) = n.attempts.remove(&sid) {
                            n.draining.remove(&a.key);
                        }
                    }
                }
                Ok(Inbound::Kick) | Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => return Err("내부 채널 끊김".into()),
            }

            // ── 틈틈이 할 일 ──
            if last_rx.elapsed() > SILENCE_LIMIT {
                // 서버가 멈췄는지 이 PC 의 망이 바뀌었는지 모른다 — 잠자기 탓이 아니면 흩는다(보수적, `first_redial_spread`)
                self.watch.cut = Some(Cut::Unknown);
                return Err("중계 응답 없음".into());
            }
            if last_ping.elapsed() > PING_EVERY {
                relay.send_text(frame_ping())?;
                last_ping = Instant::now();
            }
            if !ready {
                continue;
            }
            // 페어링 허용/거절
            let frames = self.pairing_tick();
            for (ch, fs, close) in frames {
                self.emit(relay, direct, ch, fs)?;
                if close {
                    self.close_chan(relay, direct, ch, CloseWhy::Timeout)?;
                }
            }
            // 지운 기기·서버 보류한 기기·허가증 재확인 실패의 통로 닫기(중계·직접 통로·진행 중 시도 모두)
            let dropped: Vec<String> = std::mem::take(&mut *self.shared.dropped.lock().unwrap_or_else(|e| e.into_inner()));
            if !dropped.is_empty() {
                self.close_devices(relay, direct, &dropped, true)?;
                self.forget_devices(&dropped);
                if let Ok(id) = self.shared.identity() {
                    self.id = id;
                }
            }
            // 단계가 낮아진 기기 — **직접 통로만** 곧바로 닫는다(R6). 중계 통로는 요청마다 실효 권한을 다시 계산하므로 그대로
            let demoted: Vec<String> = std::mem::take(&mut *self.shared.demoted.lock().unwrap_or_else(|e| e.into_inner()));
            if !demoted.is_empty() {
                self.close_devices(relay, direct, &demoted, false)?;
            }
            // 열린 통로의 기기 재확인 — 계정 기기 허가증 16분 초과(R3)·보류·계정 기기 접속 끔·PC 계정 바뀜(`grants::must_close`)
            if last_account_tick.elapsed() >= ACCOUNT_TICK {
                last_account_tick = Instant::now();
                self.account_tick(relay, direct)?;
                // 계정 PC 가 env 묶음 없이 붙어 있으면(토큰 못 받음·auth·busy) 폰이 없을 때 10분마다 다시 붙어 본다
                if self.shared.account().is_some_and(|a| a.rebind_due(self.phones())) {
                    diag("계정 연결 다시 묶기 — 중계에 다시 붙음");
                    return Ok(());
                }
            }
            // 바뀜 알림 — 직접 통로가 열린 기기는 그쪽(가장 최근 주 통로)으로만, 나머지는 예전처럼
            let changed = self.shared.changed.load(Ordering::SeqCst);
            if changed != seen_changed && sent_changed_at.elapsed() >= CHANGED_GAP {
                seen_changed = changed;
                sent_changed_at = Instant::now();
                self.send_changed(relay, direct)?;
            }
            // 세션 스킬의 화면 옮기기(RELAY.md §4-5) — 연결된 기기 표는 바뀔 때만 알리고, 걸린 알림은 그 기기 통로로만
            let now_phones = self.phone_caps();
            if now_phones != published_phones {
                self.shared.set_phones(now_phones.clone());
                published_phones = now_phones;
            }
            for ev in self.shared.take_focus() {
                self.send_focus(relay, direct, &ev)?;
            }
            // 푸시 — 폰 앱이 열려 있지 않을 때만, 20초에 한 번까지
            let finished = self.shared.finished.load(Ordering::SeqCst);
            if finished != seen_finished {
                seen_finished = finished;
                push_due = true;
            }
            // 예약이 전달되지 못했다는 알림 — 같은 푸시 통로, 종류만 다르다(내용 없음)
            let sched = self.shared.sched_alert.load(Ordering::SeqCst);
            if sched != seen_sched {
                seen_sched = sched;
                push_due = true;
                if let Ok(mut k) = self.shared.sched_kinds.lock() {
                    push_kinds.append(&mut k);
                }
            }
            if push_due && last_push.elapsed() >= PUSH_GAP {
                push_due = false;
                // 예약 알림이 섞이면 예약 종류 하나만(못 받음 > 놓침 > 다시 받을 수 있음), 없으면 결과 푸시(k 없음)
                let kind = crate::sched::pick_push_kind(&push_kinds);
                push_kinds.clear();
                if self.phones() == 0 && super::push_enabled(self.conn) {
                    last_push = Instant::now();
                    self.push(kind);
                }
            }
            // 이미지 위임 허용 대기 푸시(RELAY §4-9) — 결과 푸시와 다른 통(서버 `prompt`)·다른 간격. `imgreq1` 을 알린 자격 기기 중
            // 지금 연결돼 있지 않은 계정에만, 20초에 한 번 · 하루 상한. 내용 없음(서버의 고정 문구)
            let img = self.shared.img_alert.load(Ordering::SeqCst);
            if img != seen_img {
                seen_img = img;
                for k in self.shared.take_img_kinds() {
                    if !img_kinds.contains(&k) {
                        img_kinds.push(k);
                    }
                }
            }
            if !img_kinds.is_empty() && img_push.ready(Instant::now()) {
                let connected: HashSet<String> = self.phone_caps().into_keys().collect();
                let tickets = super::img_rpc::push_targets(self.conn, &connected);
                let day = chrono::Local::now().format("%Y-%m-%d").to_string();
                if !tickets.is_empty() {
                    if let Some(kind) = img_push.take(&img_kinds, Instant::now(), &day) {
                        self.push_img(kind, tickets);
                    }
                }
                img_kinds.clear();
            }
            // 작업 위임 허용 대기 푸시(RELAY §4-10) — 이미지와 같은 서버 값·같은 길, 받을 기기는 `dlgreq1` 을 알린 자격 기기만
            let dlg = self.shared.dlg_alert.load(Ordering::SeqCst);
            if dlg != seen_dlg {
                seen_dlg = dlg;
                for k in self.shared.take_dlg_kinds() {
                    if !dlg_kinds.contains(&k) {
                        dlg_kinds.push(k);
                    }
                }
            }
            if !dlg_kinds.is_empty() && dlg_push.ready(Instant::now()) {
                let connected: HashSet<String> = self.phone_caps().into_keys().collect();
                let tickets = super::dlg_rpc::push_targets(self.conn, &connected);
                let day = chrono::Local::now().format("%Y-%m-%d").to_string();
                if !tickets.is_empty() {
                    if let Some(kind) = dlg_push.take(&dlg_kinds, Instant::now(), &day) {
                        self.push_img(kind, tickets);
                    }
                }
                dlg_kinds.clear();
            }
            // 허용 확인·질문 대기 푸시(RELAY §4-11) — 이미지와 같은 서버 값·같은 길, 받을 기기는 `perm1` 을 알린 자격 기기만(설정 기본 꺼짐)
            let perm = self.shared.perm_alert.load(Ordering::SeqCst);
            if perm != seen_perm {
                seen_perm = perm;
                for k in self.shared.take_perm_kinds() {
                    if !perm_kinds.contains(&k) {
                        perm_kinds.push(k);
                    }
                }
            }
            if !perm_kinds.is_empty() && perm_push.ready(Instant::now()) {
                let connected: HashSet<String> = self.phone_caps().into_keys().collect();
                let tickets = super::perm_rpc::push_targets(self.conn, &connected);
                let day = chrono::Local::now().format("%Y-%m-%d").to_string();
                if !tickets.is_empty() {
                    if let Some(kind) = perm_push.take(&perm_kinds, Instant::now(), &day) {
                        self.push_img(kind, tickets);
                    }
                }
                perm_kinds.clear();
            }
            // 직접 통로 점검 — 무수신·꺼짐·허가증 낡음·보류(0.5초에 한 번)
            if (!direct.is_empty() || self.has_attempts()) && last_direct_tick.elapsed() >= IDLE_TICK {
                last_direct_tick = Instant::now();
                self.direct_tick(relay, direct)?;
            }
        }
    }

    /// 암호문 한 프레임을 중계로 보내고 전송량에 적는다.
    fn send_d(&mut self, relay: &mut dyn RelaySink, ch: i64, f: &[u8]) -> Result<(), String> {
        let text = frame_d(ch, &b64(f));
        let n = text.len();
        relay.send_text(text)?;
        self.sent.push_back((Instant::now(), n));
        Ok(())
    }

    /// 통로 하나로 프레임들을 보낸다(중계는 `d`, 직접 통로는 송신 전 길이 검사)
    fn emit(&mut self, relay: &mut dyn RelaySink, direct: &mut HashMap<i64, DirectEntry>, ch: i64, frames: Vec<Vec<u8>>) -> Result<(), String> {
        if !is_direct(ch) {
            for f in frames {
                self.send_d(relay, ch, &f)?;
            }
            return Ok(());
        }
        let Some(e) = direct.get(&ch) else { return Ok(()) };
        let tx = e.tx.clone();
        for f in frames {
            match tx.try_send(f) {
                Ok(()) => {}
                Err(TxError::TooBig { len, max }) => {
                    // 설계상 일어나지 않는다(봉인 조각이 한도 안) — 이미 봉인한 뒤라 Noise 순서가 어긋나므로 이 통로는 버린다(중계로 복귀)
                    diag(&format!("직접 통로 송신 전 길이 검사에 걸림 {len}B > {max}B — 통로를 닫음"));
                    return self.close_chan(relay, direct, ch, CloseWhy::Failed);
                }
                Err(TxError::Closed) => return self.close_chan(relay, direct, ch, CloseWhy::Failed),
            }
        }
        Ok(())
    }

    /// 통로를 닫는다 — 중계는 `close` 프레임, 직접 통로는 데이터 채널·PeerConnection 을 닫고 클라이언트에 `p2p_close`
    fn close_chan(&mut self, relay: &mut dyn RelaySink, direct: &mut HashMap<i64, DirectEntry>, ch: i64, why: CloseWhy) -> Result<(), String> {
        self.remove_chan(ch);
        if is_direct(ch) {
            if let Some(e) = direct.remove(&ch) {
                e.tx.close(why);
            }
            Ok(())
        } else {
            relay.send_text(frame_close(ch))
        }
    }

    /// 표에서 지우고 그 기기의 경로 표시를 고친다
    fn remove_chan(&mut self, ch: i64) {
        let pid = match self.chans.remove(&ch) {
            Some(Chan::Ready { pid, .. }) => Some(pid),
            Some(Chan::DirectAwait { meta, .. }) => Some(meta.pid),
            _ => None,
        };
        if let Some(p) = pid {
            self.refresh_path(&p);
        }
        if !is_direct(ch) {
            if let Ok(mut n) = self.shared.net.lock() {
                n.env_chans.remove(&ch);
            }
        }
    }

    /// 인사를 마친 통로 — 경로 표시를 고치고 접속 기록(경로만 — IP 없음, 90일 `grants::record_access`)을 남긴다
    fn note_access(&self, pid: &str, path: Path) {
        self.refresh_path(pid);
        let _ = grants::record_access(self.conn, pid, path.label(), chrono::Utc::now());
    }

    /// `hello.r` 선택 필드(caps 를 보낸 새 클라이언트에게만 — 설계 §6-8): 실효 단계 `level` · 종류 확정 `kind_confirmed`
    fn add_hello_extra(&self, r: &mut Value, pid: &str) {
        if let (Some(o), Value::Object(extra)) = (r.as_object_mut(), rpc::hello_extra(self.conn, pid)) {
            o.extend(extra);
        }
    }

    /// 제안을 모르는 기기의 페어링 시도 — 화면이 "다른 기기가 N번 시도했어요"를 보인다(자동 폐기 없음, §5-10)
    fn count_offer_attempt(&self) {
        if let Some(o) = self.shared.offer.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
            o.attempts = o.attempts.saturating_add(1);
        }
    }

    fn refresh_path(&self, pid: &str) {
        let mut best: Option<Path> = None;
        for c in self.chans.values() {
            if let Chan::Ready { pid: p, greeted: true, link, .. } = c {
                if p == pid {
                    match link.path {
                        d @ Path::Direct { .. } => best = Some(d),
                        Path::Relay if best.is_none() => best = Some(Path::Relay),
                        Path::Relay => {}
                    }
                }
            }
        }
        let changed = self.shared.net.lock().map(|mut n| n.paths.set(pid, best.map(|p| p.label()).unwrap_or("offline"))).unwrap_or(false);
        // 경로가 바뀌었다 — 권한 미러(표시용 path)를 깨운다(망 잠금 밖에서)
        if changed {
            self.shared.poke_mirror();
        }
    }

    /// 그 기기들의 통로를 닫는다 — `relay_too` 면 중계 통로까지, 아니면 직접 통로(열린 것·여는 중)와 진행 중 시도만
    fn close_devices(&mut self, relay: &mut dyn RelaySink, direct: &mut HashMap<i64, DirectEntry>, pids: &[String], relay_too: bool) -> Result<(), String> {
        let chs: Vec<i64> = self
            .chans
            .iter()
            .filter(|(ch, c)| (relay_too || is_direct(**ch)) && matches!(c, Chan::Ready { pid, .. } | Chan::DirectAwait { meta: DirectMeta { pid, .. }, .. } if pids.contains(pid)))
            .map(|(ch, _)| *ch)
            .collect();
        for ch in chs {
            diag(&format!("ch={ch} 기기 통로 닫음({})", if relay_too { "해제·보류" } else { "단계 낮춤" }));
            self.close_chan(relay, direct, ch, CloseWhy::Off)?;
        }
        if let Ok(n) = self.shared.net.lock() {
            // 스스로 해제한 기기의 정상 종료 중인 직접 통로는 건너뛴다 — 해제 응답을 다 보내고 스스로 닫힌다(최대 2초, `Net::draining`)
            for a in n.attempts.values().filter(|a| pids.contains(&a.pid) && !n.draining(a.key)) {
                a.kill(CloseWhy::Off, true);
            }
        }
        Ok(())
    }

    /// 열린 통로(인사를 마친 것)의 기기마다 `grants::must_close` — 계정 기기 허가증 16분 초과(R3)·서버 보류·계정 기기 접속 끔·
    /// PC 계정 바뀜이면 그 기기의 통로(중계·직접)를 닫는다. 없어진 기기도 닫는다(보통은 `dropped` 가 먼저 닫는다)
    fn account_tick(&mut self, relay: &mut dyn RelaySink, direct: &mut HashMap<i64, DirectEntry>) -> Result<(), String> {
        let pids: HashSet<String> = self
            .chans
            .values()
            .filter_map(|c| match c {
                Chan::Ready { pid, greeted: true, .. } => Some(pid.clone()),
                _ => None,
            })
            .collect();
        if pids.is_empty() {
            return Ok(());
        }
        let now = chrono::Utc::now();
        let close: Vec<String> = pids.into_iter().filter(|p| grants::load(self.conn, p).is_none_or(|g| grants::must_close(self.conn, &g, now))).collect();
        if !close.is_empty() {
            diag(&format!("기기 재확인으로 통로 닫음 {}대", close.len()));
            self.close_devices(relay, direct, &close, true)?;
        }
        Ok(())
    }

    /// 지운 기기의 재전송 기억·경로 표시를 버린다(진행 중 시도는 `close_devices` 가 이미 멈췄다)
    fn forget_devices(&mut self, pids: &[String]) {
        let Ok(mut n) = self.shared.net.lock() else { return };
        for p in pids {
            n.xid.forget(p);
            n.paths.forget(p);
        }
    }

    fn send_changed(&mut self, relay: &mut dyn RelaySink, direct: &mut HashMap<i64, DirectEntry>) -> Result<(), String> {
        let msg = json!({"ev": "changed"}).to_string();
        let direct_pids: HashSet<String> = self
            .chans
            .iter()
            .filter_map(|(ch, c)| match c {
                Chan::Ready { pid, greeted: true, .. } if is_direct(*ch) => Some(pid.clone()),
                _ => None,
            })
            .collect();
        let mut out = Vec::new();
        for (ch, c) in self.chans.iter_mut() {
            if let Chan::Ready { sess, pid, greeted, link, .. } = c {
                let send = if is_direct(*ch) { *greeted } else { !direct_pids.contains(pid) };
                if send {
                    if let Ok(fs) = sess.seal_chunked(msg.as_bytes(), link.chunk) {
                        out.push((*ch, fs));
                    }
                }
            }
        }
        for (ch, fs) in out {
            if is_direct(ch) {
                self.emit(relay, direct, ch, fs)?;
            } else {
                // 예전처럼 전송량 창에 세지 않는다(바뀜 알림은 작다)
                for f in fs {
                    relay.send_text(frame_d(ch, &b64(&f)))?;
                }
            }
        }
        Ok(())
    }

    /// 인사를 마친 기기마다 `focus1` 을 알린 통로가 하나라도 있나(세션 스킬 — `Shared::phones`)
    fn phone_caps(&self) -> HashMap<String, bool> {
        let mut out: HashMap<String, bool> = HashMap::new();
        for c in self.chans.values() {
            if let Chan::Ready { pid, greeted: true, link, .. } = c {
                let focus = link.caps().has(Caps::FOCUS1);
                let e = out.entry(pid.clone()).or_insert(false);
                *e = *e || focus;
            }
        }
        out
    }

    /// `{"ev":"focus"}` 를 **그 기기의** `focus1` 통로에만 — 직접 통로가 열려 있으면 그쪽으로만(바뀜 알림과 같은 규칙).
    /// 다른 기기·옛 폰(caps 없음)에는 아무것도 가지 않는다. 그사이 연결이 끊겼으면 조용히 버린다
    fn send_focus(&mut self, relay: &mut dyn RelaySink, direct: &mut HashMap<i64, DirectEntry>, ev: &super::FocusEvent) -> Result<(), String> {
        let msg = ev.frame();
        let wants = |c: &Chan| matches!(c, Chan::Ready { pid, greeted: true, link, .. } if *pid == ev.pid && link.caps().has(Caps::FOCUS1));
        let has_direct = self.chans.iter().any(|(ch, c)| is_direct(*ch) && wants(c));
        let mut out = Vec::new();
        for (ch, c) in self.chans.iter_mut() {
            if !wants(c) || is_direct(*ch) != has_direct {
                continue;
            }
            if let Chan::Ready { sess, link, .. } = c {
                if let Ok(fs) = sess.seal_chunked(msg.as_bytes(), link.chunk) {
                    out.push((*ch, fs));
                }
            }
        }
        for (ch, fs) in out {
            self.emit(relay, direct, ch, fs)?;
        }
        Ok(())
    }

    /// 최근 60초 전송량이 중계 한도의 3/4 을 넘었나
    fn out_busy(&mut self) -> bool {
        while self.sent.front().is_some_and(|(t, _)| t.elapsed() > OUT_WINDOW) {
            self.sent.pop_front();
        }
        self.sent.len() >= OUT_FRAMES_SOFT || self.sent.iter().map(|(_, n)| n).sum::<usize>() >= OUT_BYTES_SOFT
    }

    fn phones(&self) -> usize {
        // hello(계정 대조)까지 통과한 통로만 — 말 없는 통로가 "폰이 보고 있음"으로 세여 푸시를 막지 않게.
        // 직접 통로는 같은 기기의 중계 통로(대기)와 짝이므로 중계 통로가 없을 때만 센다
        let relay_pids: HashSet<&str> = self
            .chans
            .iter()
            .filter_map(|(ch, c)| match c {
                Chan::Ready { pid, confirmed: true, greeted: true, .. } if !is_direct(*ch) => Some(pid.as_str()),
                _ => None,
            })
            .collect();
        self.chans
            .iter()
            .filter(|(ch, c)| match c {
                Chan::Ready { confirmed: true, greeted: true, pid, .. } => !is_direct(**ch) || !relay_pids.contains(pid.as_str()),
                _ => false,
            })
            .count()
    }

    /// 암호문 하나 → 보낼 암호문들. Err 면 통로를 닫는다.
    fn on_data(&mut self, ch: i64, bytes: &[u8]) -> Result<Vec<Vec<u8>>, String> {
        let state = self.chans.remove(&ch).ok_or("모르는 통로")?;
        match state {
            Chan::Await { .. } => {
                let (mode, pid, msg1) = crypto::split_first(bytes).ok_or("첫 메시지 형식")?;
                if mode == MODE_PAIR && pid != [0u8; 16] {
                    // 방법 C — pid 자리가 묶인 제안 번호(설계 §5-4). 첫 메시지를 풀어 상대 정적키가 제안의 cpk 일 때만 제안을 꺼낸다
                    let b = approve::peek_bound(self.shared, &pid, Instant::now()).ok_or("묶인 제안 없음")?;
                    let (remote, out, sess, h) = Responder::new(&self.id.key, &b.s, MODE_PAIR, &pid)?.respond_with_hash(msg1)?;
                    if remote != b.cpk {
                        return Err("묶인 제안의 기기 키가 아님".into());
                    }
                    let b = approve::take_bound(self.shared, &pid, Instant::now()).ok_or("묶인 제안 없음")?;
                    self.chans.insert(ch, Chan::Pairing { sess, remote, hello: None, since: Instant::now(), sas: crypto::sas(&h), bound: Some(b) });
                    Ok(vec![out])
                } else if mode == MODE_PAIR {
                    let s = {
                        let offer = self.shared.offer.lock().unwrap_or_else(|e| e.into_inner());
                        match offer.as_ref() {
                            Some(o) if !o.used && Instant::now() < o.expires => o.s,
                            _ => return Err("페어링 제안 없음".into()),
                        }
                    };
                    let (remote, out, sess, h) = match Responder::new(&self.id.key, &s, MODE_PAIR, &pid).and_then(|r| r.respond_with_hash(msg1)) {
                        Ok(x) => x,
                        Err(e) => {
                            // 제안을 모르는 기기의 시도 — 세어서 화면에 보인다(자동 폐기는 하지 않는다, 설계 §5-10)
                            self.count_offer_attempt();
                            return Err(e);
                        }
                    };
                    self.chans.insert(ch, Chan::Pairing { sess, remote, hello: None, since: Instant::now(), sas: crypto::sas(&h), bound: None });
                    Ok(vec![out])
                } else if mode == MODE_CONNECT {
                    let pid_hex = hex(&pid);
                    let dev = device(self.conn, &pid_hex).ok_or("모르는 기기")?;
                    let psk = *self.id.psks.get(&pid_hex).ok_or("저장된 기기 비밀이 없음")?;
                    let (remote, out, sess) = Responder::new(&self.id.key, &psk, MODE_CONNECT, &pid)?.respond(msg1)?;
                    if unhex(&dev.phone_pub).as_deref() != Some(&remote[..]) {
                        return Err("기기 키가 다름".into());
                    }
                    self.chans.insert(ch, Chan::Ready { sess, pid: pid_hex, window: Instant::now(), calls: 0, confirmed: false, greeted: false, opened: Instant::now(), link: Link::relay() });
                    Ok(vec![out])
                } else {
                    Err("방식".into())
                }
            }
            Chan::DirectAwait { meta, lan_pair, .. } => {
                // 직접 통로의 첫 메시지 = 0x02 ‖ pid ‖ msg1 — 이 시도를 연 기기만, 페어링(0x01)은 거절(§6-5)
                let (mode, pid, msg1) = crypto::split_first(bytes).ok_or("첫 메시지 형식")?;
                if mode != MODE_CONNECT {
                    return Err("직접 통로는 연결 모드만".into());
                }
                let pid_hex = hex(&pid);
                if pid_hex != meta.pid {
                    return Err("시도를 연 기기가 아님".into());
                }
                let dev = device(self.conn, &pid_hex).ok_or("모르는 기기")?;
                let psk = *self.id.psks.get(&pid_hex).ok_or("저장된 기기 비밀이 없음")?;
                let (remote, out, sess) = Responder::new(&self.id.key, &psk, MODE_CONNECT, &pid)?.respond(msg1)?;
                if unhex(&dev.phone_pub).as_deref() != Some(&remote[..]) {
                    return Err("기기 키가 다름".into());
                }
                let link = Link::direct(&meta, lan_pair);
                self.chans.insert(ch, Chan::Ready { sess, pid: pid_hex, window: Instant::now(), calls: 0, confirmed: false, greeted: false, opened: Instant::now(), link });
                Ok(vec![out])
            }
            Chan::Pairing { mut sess, remote, hello, since, sas, bound } => {
                // IKpsk2 는 psk 를 둘째 메시지에서 섞는다 — 제안 비밀을 모르는 기기는 여기서 처음 걸린다. 세어서 화면에 보인다(자동 폐기 없음)
                let msg = match sess.open(bytes) {
                    Ok(m) => m,
                    Err(e) => {
                        if bound.is_none() {
                            self.count_offer_attempt();
                        }
                        return Err(e);
                    }
                };
                let Some(msg) = msg else {
                    self.chans.insert(ch, Chan::Pairing { sess, remote, hello, since, sas, bound });
                    return Ok(vec![]);
                };
                if hello.is_some() {
                    return Err("허용 전에는 hello 한 번만".into());
                }
                let req: Value = serde_json::from_slice(&msg).map_err(|_| "JSON")?;
                if req["m"] != "hello" {
                    return Err("페어링은 hello 로 시작".into());
                }
                let rid = req["id"].as_i64().unwrap_or(0);
                if let Some(b) = bound {
                    return self.pair_bound(ch, sess, remote, rid, &req["p"], b);
                }
                let name = super::clean_name(req["p"]["name"].as_str().unwrap_or(""));
                // psk 를 아는 폰이 왔다 — 이 제안은 다시 못 쓴다
                if let Some(o) = self.shared.offer.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
                    o.used = true;
                }
                // 출처(QR 기기 / 계정 기기): 계정 PC 에서 허가증 검증이 실패하면 `permit` 으로 거절하고 통로는 남긴다 —
                // 클라이언트가 사람에게 묻고 허가증 없이 hello 를 다시 보낸다(조용한 강등 금지, 설계 §0-1 R5). 허가증 없는 옛 폰은 그대로
                let permits = self.shared.permit_check();
                let permit = match approve::pair_origin(self.conn, &req["p"], &remote, &*permits) {
                    Ok(p) => p,
                    Err((code, msg)) => {
                        diag(&format!("ch={ch} 페어링 hello 거절 {code}"));
                        let frames = sess.seal(json!({"id": rid, "ok": false, "err": code, "msg": msg}).to_string().as_bytes())?;
                        self.chans.insert(ch, Chan::Pairing { sess, remote, hello: None, since, sas, bound: None });
                        return Ok(frames);
                    }
                };
                // 허용 창에 보일 사정 — 힌트는 글로만(미리 고르지 않는다)
                let app: Option<String> = req["p"]["app"].as_str().map(|a| a.chars().filter(|c| !c.is_control()).take(64).collect());
                let ctx = approve::PairContext {
                    sas: sas.clone(),
                    origin: if permit.is_some() { "account" } else { "qr" }.into(),
                    kind_hint_device: app.as_deref().and_then(grants::Kind::hint_from_app),
                    kind_hint_server: permit.as_ref().and_then(|x| x.ck),
                    app,
                    country: permit.as_ref().and_then(|x| x.cc.clone()),
                    server_name: permit.as_ref().and_then(|x| x.nm.as_deref().map(super::names::standardize)),
                    account_match: approve::account_match(acct_of(&req["p"]).as_deref(), grants::bound_acct(self.conn).as_deref(), permit.is_some()),
                    name_altered: super::names::was_altered(req["p"]["name"].as_str().unwrap_or("")),
                    permit,
                };
                {
                    let mut pending = self.shared.pending.lock().unwrap_or_else(|e| e.into_inner());
                    if pending.is_some() {
                        let frames = sess.seal(json!({"id": rid, "ok": false, "err": "busy", "msg": "다른 기기가 허용을 기다리는 중"}).to_string().as_bytes())?;
                        self.closing.push(ch);
                        return Ok(frames);
                    }
                    *pending = Some(Pending { name: name.clone(), sas: sas.clone(), ch, requested: Instant::now(), decision: None });
                    // 앞 요청이 허용을 기다리는 동안엔 덮지 않는다(그 요청의 허가증·출처를 잃지 않게) — 허용 창 훅보다 먼저 채운다
                    *self.shared.pair_ctx.lock().unwrap_or_else(|e| e.into_inner()) = Some(ctx);
                }
                (self.hooks.on_pair_request)(&name, &sas);
                self.chans.insert(ch, Chan::Pairing { sess, remote, hello: Some((rid, req["p"].clone())), since, sas, bound: None });
                Ok(vec![])
            }
            Chan::Ready { mut sess, pid, mut window, mut calls, confirmed, mut greeted, opened, mut link } => {
                let Some(msg) = sess.open(bytes)? else {
                    // 큰 요청의 조각을 받는 중 — 직접 통로면(인사를 마친 뒤) 0.7초마다 살아 있음 알림을 보낸다([`ALIVE_EVERY`])
                    let now = Instant::now();
                    link.rx.since = Some(link.rx.since.unwrap_or(now));
                    link.rx.parts = link.rx.parts.saturating_add(1);
                    let alive = if greeted && link.path != Path::Relay && link.rx.alive_at.is_none_or(|t| now.duration_since(t) >= ALIVE_EVERY) {
                        link.rx.alive_at = Some(now);
                        link.rx.alive_sent = link.rx.alive_sent.saturating_add(1);
                        // 봉인 실패(일어나지 않는다)는 알림만 건너뛴다 — 통로는 그대로
                        sess.seal_chunked(ALIVE_MSG.as_bytes(), link.chunk).unwrap_or_default()
                    } else {
                        vec![]
                    };
                    self.chans.insert(ch, Chan::Ready { sess, pid, window, calls, confirmed: true, greeted, opened, link });
                    return Ok(alive);
                };
                let rx = std::mem::take(&mut link.rx);
                if let Some(since) = rx.since.filter(|s| link.path != Path::Relay && s.elapsed() >= SLOW_RX_LOG) {
                    diag(&format!("{pid:.8} 직접 통로 큰 요청 {}조각 {}ms · 살아 있음 알림 {}번", rx.parts + 1, since.elapsed().as_millis(), rx.alive_sent));
                }
                if !confirmed {
                    let _ = self.conn.execute("UPDATE relay_device SET last_seen = ?2 WHERE pid = ?1", params![pid, time::now_iso()]);
                }
                if window.elapsed() > Duration::from_secs(10) {
                    window = Instant::now();
                    calls = 0;
                }
                calls += 1;
                if calls > RPC_PER_10S {
                    return Err("요청이 너무 많음".into());
                }
                // 텍스트 전용(계정 기기 · 계정 경로 `open{via:"env"}` 통로 — 중계): 요청 하나의 크기 예산 — 글에 인코딩한 사진을 실어
                // 보내는 우회 방어(§8, 설정값). via=env 는 출처와 무관하게 낮추기만 한다
                let text_only = link.path == Path::Relay && (self.origin(&pid) == Origin::Account || self.via_env(ch));
                let (in_max, out_max) = if text_only { p2p::text_budget(self.conn) } else { (usize::MAX, usize::MAX) };
                let req: Value = serde_json::from_slice(&msg).map_err(|_| "JSON")?;
                let is_hello = req["m"] == "hello";
                let (mut resp, close) = if !greeted && !is_hello {
                    // 계정 대조(hello)를 거치지 않은 통로는 아무것도 받지 않는다
                    (json!({"id": req["id"], "ok": false, "err": "hello_required", "msg": "먼저 hello"}), false)
                } else if msg.len() > in_max {
                    (relay_blocked(&req["id"]), false)
                } else if link.path == Path::Relay && self.relay_congested(&req) {
                    // 중계 송신 대기열이 설정값을 넘음 — 새 요청은 처리하지 않고 `busy`(큰 응답을 더 쌓지 않는다)
                    (json!({"id": req["id"], "ok": false, "err": "busy", "msg": RELAY_BUSY_MSG}), false)
                } else if is_hello && link.path != Path::Relay {
                    self.direct_hello(&pid, &req, &link)
                } else {
                    self.call_link(ch, &pid, &req, &link)
                };
                if is_hello && resp["ok"] == true {
                    greeted = true;
                    // caps 를 보낸 클라이언트에게만 PC 능력·실효 단계·종류 확정을 싣는다(옛 폰의 hello 응답은 바이트 그대로 — D-4)
                    link.caps = Caps::parse(&req["p"]["caps"]).or_else(|| if link.path == Path::Relay { None } else { self.relay_caps(link.relay_ch, &pid) });
                    if link.caps.is_some() {
                        // 텍스트 전용 통로(계정 기기 · via=env)면 `relay_text1` 을 알린다(caps 를 보낸 새 클라이언트에게만)
                        let pc = self.pc_caps(&pid, link.caps());
                        resp["r"]["caps"] = json!(if text_only { pc.with(Caps::RELAY_TEXT1) } else { pc }.names());
                        self.add_hello_extra(&mut resp["r"], &pid);
                    }
                }
                let mut text = resp.to_string();
                if text.len() > out_max {
                    diag(&format!("{pid:.8} 중계 텍스트 예산 초과 응답 {}B — 직접 연결 안내로 바꿈", text.len()));
                    text = relay_blocked(&resp["id"]).to_string();
                }
                // 봉인 조각은 이 통로의 한도 안(직접 통로에서 상대 한도가 작으면 16,000B — §7-4)
                let frames = sess.seal_chunked(text.as_bytes(), link.chunk)?;
                let path = link.path;
                if !close {
                    self.chans.insert(ch, Chan::Ready { sess, pid: pid.clone(), window, calls, confirmed: true, greeted, opened, link });
                } else {
                    if is_direct(ch) && req["m"] == "unpair" && resp["ok"] == true {
                        // 기기가 스스로 해제 — 이 응답은 직접 통로로만 간다. 정상 종료(`DirectTx` 닫기, 최대 2초)가 다 보내고 닫을 때까지
                        // 같은 루프의 기기 닫기(`dropped`)·기기 조건 점검이 이 시도를 먼저 끊지 않게 한다(킬 스위치는 그대로 — `Net::draining`)
                        if let Ok(mut n) = self.shared.net.lock() {
                            n.draining.insert(ch, Instant::now());
                        }
                    }
                    self.closing.push(ch);
                }
                if is_hello && greeted && !close {
                    self.note_access(&pid, path);
                } else if close {
                    self.refresh_path(&pid);
                }
                Ok(frames)
            }
        }
    }

    /// 허용 대기 중인 통로에 결정이 났거나 시간이 지났으면 답을 만든다. (통로, 보낼 것, 닫을지)
    fn pairing_tick(&mut self) -> Vec<(i64, Vec<Vec<u8>>, bool)> {
        let mut out = Vec::new();
        let waiting: Vec<i64> = self
            .chans
            .iter()
            .filter(|(_, c)| matches!(c, Chan::Pairing { hello: Some(_), .. }))
            .map(|(ch, _)| *ch)
            .collect();
        // 핸드셰이크를 안 하는 통로(10초)·핸드셰이크만 하고 말이 없는 통로(30초)는 닫는다 — 폰 자리 점거 방지
        let stale: Vec<i64> = self
            .chans
            .iter()
            .filter(|(_, c)| match c {
                Chan::Await { since } | Chan::DirectAwait { since, .. } => since.elapsed() > AWAIT_LIMIT,
                Chan::Pairing { hello: None, since, .. } => since.elapsed() > Duration::from_secs(30),
                Chan::Ready { greeted: false, opened, .. } => opened.elapsed() > Duration::from_secs(30),
                _ => false,
            })
            .map(|(ch, _)| *ch)
            .collect();
        for ch in stale {
            self.chans.remove(&ch);
            out.push((ch, vec![], true));
        }
        if waiting.is_empty() {
            // 허용을 기다리던 통로가 사라졌으면(폰이 나감·끊김) 요청도 치운다 — 안 그러면 다음 페어링이 계속 busy 다
            let mut p = self.shared.pending.lock().unwrap_or_else(|e| e.into_inner());
            if p.is_some() {
                *p = None;
            }
            return out;
        }
        let (decision, decided_ch) = {
            let mut p = self.shared.pending.lock().unwrap_or_else(|e| e.into_inner());
            let ch = p.as_ref().map(|pd| pd.ch);
            let d = match p.as_ref() {
                Some(pd) if !waiting.contains(&pd.ch) => Some((false, false)), // 요청한 통로가 없다
                Some(pd) if pd.decision.is_some() => pd.decision,
                Some(pd) if pd.requested.elapsed() > APPROVAL_TTL => Some((false, false)),
                None => Some((false, false)),
                _ => None,
            };
            if d.is_some() {
                *p = None;
            }
            (d, ch)
        };
        // 둘째 값(옛 "답 허용")은 쓰지 않는다 — 단계·종류는 허용 창이 남긴 `pair_grant`(확인 코드로 묶임)에서
        let Some((approve, _)) = decision else { return out };
        for ch in waiting {
            let Some(Chan::Pairing { mut sess, remote, hello: Some((rid, p)), sas, .. }) = self.chans.remove(&ch) else { continue };
            let approve = approve && decided_ch == Some(ch);
            if !approve {
                let f = sess.seal(json!({"id": rid, "ok": false, "err": "denied", "msg": "PC 에서 거절했거나 시간이 지났습니다"}).to_string().as_bytes()).unwrap_or_default();
                out.push((ch, f, true));
                continue;
            }
            match self.add_device(&remote, &p, &sas) {
                Ok((pid, psk)) => {
                    let caps = Caps::parse(&p["caps"]);
                    let resp = self.paired_response(rid, &pid, &psk, caps);
                    let f = sess.seal(resp.to_string().as_bytes()).unwrap_or_default();
                    // 페어링 hello 가 곧 계정을 정한 hello 다(add_device 가 acct 를 기록)
                    let link = Link { caps, ..Link::relay() };
                    self.chans.insert(ch, Chan::Ready { sess, pid: hex(&pid), window: Instant::now(), calls: 0, confirmed: true, greeted: true, opened: Instant::now(), link });
                    self.note_access(&hex(&pid), Path::Relay);
                    out.push((ch, f, false));
                    (self.hooks.on_local_change)(vec![]);
                }
                Err(e) => {
                    let f = sess.seal(json!({"id": rid, "ok": false, "err": "internal", "msg": e}).to_string().as_bytes()).unwrap_or_default();
                    out.push((ch, f, true));
                }
            }
        }
        out
    }

    /// 새 기기의 페어링 응답 — 실효 권한(새 기기 기본은 보기만 — 허용 창에서 고른 단계·종류대로) + `paired`.
    /// caps 를 보낸 새 클라이언트에게만 PC 능력·실효 단계·종류 확정을 더 싣는다(옛 폰은 0.10.1 과 같은 모양)
    fn paired_response(&self, rid: i64, pid: &[u8; 16], psk: &[u8; 32], caps: Option<Caps>) -> Value {
        let pid_hex = hex(pid);
        let (r, m, s) = device(self.conn, &pid_hex).map(|d| (d.can_reply, d.can_manage, d.can_schedule)).unwrap_or((false, false, false));
        let mut body = json!({
            "desktop": self.name, "version": self.version, "can_reply": r, "can_manage": m, "can_schedule": s,
            "paired": {"pid": b64(pid), "psk": b64(psk), "room": self.id.room()}
        });
        if let Some(c) = caps {
            body["caps"] = json!(self.pc_caps(&pid_hex, c).names());
            self.add_hello_extra(&mut body, &pid_hex);
        }
        json!({"id": rid, "ok": true, "r": body})
    }

    /// 허용 창에서 고른 단계·종류(`pair_grant`)와 허가증(`pair_ctx`)으로 새 기기 행을 만든다 — 규칙은 `grants::insert_device`
    /// (종류를 고르지 않았으면 보기만 · 기기 관리 권한 0). 둘 다 이 요청의 확인 코드에 묶인 것만 쓴다.
    fn add_device(&mut self, remote: &[u8; 32], p: &Value, sas: &str) -> Result<([u8; 16], [u8; 32]), String> {
        let grant = self.shared.pair_grant.lock().unwrap_or_else(|e| e.into_inner()).take().filter(|g| g.sas == sas);
        let permit = self.shared.pair_ctx.lock().unwrap_or_else(|e| e.into_inner()).take().filter(|c| c.sas == sas).and_then(|c| c.permit);
        let pid: [u8; 16] = random();
        let psk: [u8; 32] = random();
        let pid_hex = hex(&pid);
        self.id = self.shared.update_identity(|id| {
            id.psks.insert(pid_hex.clone(), psk);
        })?;
        let now = chrono::Utc::now();
        grants::insert_device(
            self.conn,
            &grants::NewDevice {
                pid: &pid_hex,
                name: p["name"].as_str().unwrap_or(""),
                phone_pub: &hex(remote),
                ticket: ticket_of(p),
                acct: acct_of(p),
                app: p["app"].as_str().map(str::to_string),
                origin: if permit.is_some() { Origin::Account } else { Origin::Qr },
                cid: permit.as_ref().map(|x| x.cid.clone()),
                permit_acct: permit.as_ref().map(|x| x.acct.clone()),
                kind: grant.as_ref().and_then(|g| g.kind),
                level: grant.as_ref().map(|g| g.level).unwrap_or(grants::Level::View),
                approved_by: None,
                reply_requested: false,
            },
            now,
        )?;
        if let Some(x) = &permit {
            grants::record_permit_ok(self.conn, &pid_hex, x.cap, x.p2p, &x.acct, now)?;
        }
        Ok((pid, psk))
    }

    /// 방법 C — 묶인 제안으로 맺은 통로의 hello: 허용 창 없이 허가증(link)·승인 기기의 **지금** 권한으로 들인다
    /// (보기만 · 종류 미확정 · `approved_by` — `approve::admit_bound`). 실패하면 이유를 보내고 통로를 닫는다(제안은 1회용 — 이미 꺼냈다)
    fn pair_bound(&mut self, ch: i64, mut sess: Session, remote: [u8; 32], rid: i64, p: &Value, b: approve::BoundOffer) -> Result<Vec<Vec<u8>>, String> {
        let mut refuse = |sess: &mut Session, code: &str, msg: &str| -> Result<Vec<Vec<u8>>, String> {
            diag(&format!("ch={ch} 원격 승인 hello 거절 {code}"));
            let f = sess.seal(json!({"id": rid, "ok": false, "err": code, "msg": msg}).to_string().as_bytes())?;
            self.closing.push(ch);
            Ok(f)
        };
        let permits = self.shared.permit_check();
        let permit = match p["permit"].as_str() {
            Some(raw) => match permits.check(raw, Purpose::Link, &remote, None) {
                Ok(x) => Some(x),
                Err(e) => return refuse(&mut sess, "permit", &e),
            },
            None => None, // admit_bound 가 `permit` 으로 거절한다
        };
        let pid: [u8; 16] = random();
        let psk: [u8; 32] = random();
        let pid_hex = hex(&pid);
        // 행을 먼저(권한 검사가 여기서 끝난다) — 비밀 파일은 그 뒤에. 비밀 파일을 못 쓰면 행을 되돌린다
        if let Err((code, msg)) = approve::admit_bound(self.conn, self.shared, &b, &pid_hex, &remote, p, permit.as_ref(), chrono::Utc::now()) {
            return refuse(&mut sess, code, &msg);
        }
        match self.shared.update_identity(|id| {
            id.psks.insert(pid_hex.clone(), psk);
        }) {
            Ok(id) => self.id = id,
            Err(e) => {
                let _ = self.conn.execute("DELETE FROM relay_device WHERE pid = ?1", params![pid_hex]);
                return refuse(&mut sess, "internal", &e);
            }
        }
        let caps = Caps::parse(&p["caps"]);
        let resp = self.paired_response(rid, &pid, &psk, caps);
        let frames = sess.seal(resp.to_string().as_bytes())?;
        let link = Link { caps, ..Link::relay() };
        self.chans.insert(ch, Chan::Ready { sess, pid: pid_hex.clone(), window: Instant::now(), calls: 0, confirmed: true, greeted: true, opened: Instant::now(), link });
        self.note_access(&pid_hex, Path::Relay);
        (self.hooks.on_local_change)(vec![]);
        Ok(frames)
    }

    /// RPC 하나 → (응답, 통로를 닫을지) — 중계 통로(옛 폰과 같은 경로). 호환 시험이 이 입구로 옛 폰을 재현한다
    #[cfg_attr(not(test), allow(dead_code))]
    fn call(&mut self, pid: &str, req: &Value) -> (Value, bool) {
        self.call_on(pid, req, false, Caps::default())
    }

    /// `direct` 면 중계 전송량 예산(큰 사진 미루기)을 보지 않는다 — 직접 통로는 서버를 지나지 않는다.
    /// `caps` = 이 통로의 클라이언트가 `hello` 에 알린 능력(옛 폰은 없음) — `sess1` 이 없으면 세션 목록·정리 요청은 예전처럼 `unknown_method`
    fn call_on(&mut self, pid: &str, req: &Value, direct: bool, caps: Caps) -> (Value, bool) {
        let id = req["id"].clone();
        let p = &req["p"];
        let Some(dev) = device(self.conn, pid) else {
            return (json!({"id": id, "ok": false, "err": "unpaired", "msg": "PC 에서 연결이 해제됐습니다"}), true);
        };
        let caller = rpc::Caller { pid, can_reply: dev.can_reply, can_manage: dev.can_manage, can_schedule: dev.can_schedule };
        // 예약 rpc 거절의 사유 코드(rpc::REASON_CODES) — 오류 프레임 최상위 `reason_code`. 다른 요청은 늘 None(프레임 그대로)
        let mut reason_code: Option<&'static str> = None;
        let res: rpc::RpcResult = match req["m"].as_str().unwrap_or("") {
            "hello" => {
                // 기기는 처음 연결한 코노티 계정에 묶인다 — 같은 폰에서 다른 계정으로 로그인하면 이 PC 를 볼 수 없다
                // (계정 원문이 아니라 해시 acct 로 대조한다. 계정 없이 페어링한 옛 기기는 처음 온 계정에 묶인다)
                if let Some(bound) = dev.acct.as_deref() {
                    if acct_of(p).as_deref() != Some(bound) {
                        diag(&format!("{pid:.8} hello 거절: 다른 계정"));
                        return (
                            json!({"id": id, "ok": false, "err": "account", "msg": "이 PC 는 다른 코노티 계정에 연결돼 있습니다"}),
                            true,
                        );
                    }
                }
                // 계정 기기의 중계 접속은 허가증(connect)을 검증해야 한다(§5-3) — 실패면 거절·닫기만(보류는 바꾸지 않는다, R2).
                // 직접 통로 hello 는 허가증을 싣지 않는다(같은 기기 중계 통로의 sid + 허가증 16분 — `direct_hello`)
                if !direct && dev.origin == Origin::Account {
                    if let Err(msg) = self.connect_permit(pid, &dev, p) {
                        diag(&format!("{pid:.8} hello 거절: 허가증"));
                        return (json!({"id": id, "ok": false, "err": "permit", "msg": msg}), true);
                    }
                }
                let _ = self.conn.execute(
                    "UPDATE relay_device SET last_seen = ?2, ticket = COALESCE(?3, ticket), acct = COALESCE(?4, acct) WHERE pid = ?1",
                    params![pid, time::now_iso(), ticket_of(p), acct_of(p)],
                );
                grants::note_hello(self.conn, pid, p["app"].as_str());
                // 허가증으로 상한이 바뀌었을 수 있다 — 응답은 지금 실효 권한으로
                let dev = device(self.conn, pid).unwrap_or(dev);
                Ok(json!({"desktop": self.name, "version": self.version, "can_reply": dev.can_reply, "can_manage": dev.can_manage, "can_schedule": dev.can_schedule}))
            }
            // 열린 통로 재확인(R3 — 클라이언트는 12분마다, 직접 통로 포함). 실패면 그 기기의 통로를 모두 닫는다
            "permit_refresh" => {
                if dev.origin != Origin::Account {
                    Err(("bad_request", "QR 기기는 허가증이 없습니다".into()))
                } else {
                    match self.connect_permit(pid, &dev, p) {
                        Ok(()) => Ok(json!({})),
                        Err(msg) => {
                            diag(&format!("{pid:.8} 허가증 재확인 실패 — 통로를 닫음"));
                            if let Ok(mut d) = self.shared.dropped.lock() {
                                d.push(pid.to_string());
                            }
                            self.shared.wake();
                            Err(("permit", msg))
                        }
                    }
                }
            }
            "sessions" => rpc::sessions(self.conn, p, &caller),
            "chat" => rpc::chat(self.conn, p, &caller),
            "turn" => rpc::turn(self.conn, p, &caller),
            "read" => rpc::read(self.conn, p, &caller).map(|n| {
                if n > 0 {
                    (self.hooks.on_local_change)(vec![]);
                    self.shared.bump_changed();
                }
                json!({})
            }),
            "reply" => {
                let r = rpc::reply(self.conn, p, &caller);
                if r.is_ok() {
                    (self.hooks.on_local_change)(p["sid"].as_str().map(|s| vec![s.to_string()]).unwrap_or_default());
                }
                r
            }
            // 경로를 rpc 에 넘긴다 — 계정 기기는 중계에서 첨부 거절(R16), 직접 통로는 됨
            "att" => rpc::att_via(self.conn, p, &caller, direct),
            "att_get" if !direct && self.out_busy() => Err(("busy", "PC 가 방금 많이 보냈어요. 잠시 뒤 다시 열어 주세요".into())),
            "att_get" => rpc::att_get_via(self.conn, p, &caller, direct),
            "manage" | "tidy" => {
                let r = if req["m"] == "manage" { rpc::manage(self.conn, p, &caller) } else { rpc::tidy(self.conn, p, &caller) };
                if r.is_ok() {
                    // PC 화면 목록·배지와 다른 폰들에 알린다
                    (self.hooks.on_local_change)(vec![]);
                    self.shared.bump_changed();
                }
                r
            }
            "sched_list" => rpc::sched_list(self.conn, p, &caller),
            // 예약 거절은 사유 코드를 오류 프레임 최상위 `reason_code` 로 함께 보낸다(0.12.0 — `err`·`msg` 는 그대로)
            "sched_warn_off" => rpc::sched_warn_off(self.conn, p, &caller).map_err(|e| {
                reason_code = e.2;
                e.into()
            }),
            "sched_add" | "sched_edit" | "sched_cancel" | "sched_act" => {
                let r = match req["m"].as_str().unwrap_or("") {
                    "sched_add" => rpc::sched_add(self.conn, p, &caller),
                    "sched_edit" => rpc::sched_edit(self.conn, p, &caller),
                    "sched_cancel" => rpc::sched_cancel(self.conn, p, &caller),
                    _ => rpc::sched_act(self.conn, p, &caller),
                }
                .map_err(|e| {
                    reason_code = e.2;
                    e.into()
                });
                if r.is_ok() {
                    // PC 화면·다른 폰에 알린다(전달 스레드는 2초 안에 처리한다)
                    (self.hooks.on_local_change)(p["sid"].as_str().map(|s| vec![s.to_string()]).unwrap_or_default());
                    self.shared.bump_changed();
                }
                r
            }
            // 0.13.0 폰의 세션 목록·정리·되돌리기(RELAY §4-6) — `sess1` 을 알린 통로에서만. 세션 스킬 CLI 와 같은 함수(`sess_rpc`)
            m if caps.has(Caps::SESS1) && super::sess_rpc::METHODS.contains(&m) => {
                let now_ms = chrono::Utc::now().timestamp_millis();
                let (r, changed) = super::sess_rpc::call(self.conn, m, p, &caller, &crate::session_cli::World::now, &self.shared.sess_limit, now_ms, Instant::now());
                if changed {
                    // PC 화면 목록·배지와 다른 폰들에 알린다(manage·tidy 와 같다)
                    (self.hooks.on_local_change)(vec![]);
                    self.shared.bump_changed();
                }
                r
            }
            // 0.13.0 폰의 음성 대화 받아쓰기(RELAY §4-7) — `voice1` 을 알린 통로에서만. 거절 사유는 예약처럼 최상위 `reason_code`.
            // PC 화면(그 세션 대화)만 새로 그린다 — 폰들에는 알리지 않는다(폰 화면에 나오지 않는다)
            m if m == super::voice_rpc::METHOD && caps.has(Caps::VOICE1) => {
                let now_ms = chrono::Utc::now().timestamp_millis();
                let (r, changed) = super::voice_rpc::call(self.conn, p, &caller, &self.shared.voice_limit, now_ms, Instant::now());
                if let Some(sid) = changed {
                    (self.hooks.on_local_change)(vec![sid]);
                }
                r.map_err(|e| {
                    reason_code = e.2;
                    e.into()
                })
            }
            // 0.13.0 폰의 구독 사용량 보기(RELAY §4-8) — `usage1` 을 알린 통로에서만. 읽기 전용(바뀜 알림·재전송 기억 없음)
            m if m == super::usage_rpc::METHOD && caps.has(Caps::USAGE1) => {
                let now_ms = chrono::Utc::now().timestamp_millis();
                super::usage_rpc::call(self.conn, p, &crate::usage::roots(), now_ms).map_err(|e| {
                    reason_code = e.2;
                    e.into()
                })
            }
            // 0.13.0 폰의 이미지 위임 허용·거부(RELAY §4-9) — `imgreq1` 을 알린 통로에서만. 판정은 PC 허용 창과 같은 함수(먼저 답한 쪽만 적용),
            // 자격(기기 관리 권한)은 요청마다 다시 본다. 거절 사유는 최상위 `reason_code`. 답했으면 다른 폰들에 알린다(PC 화면은 이미지 스레드가 1초 안에)
            m if caps.has(Caps::IMGREQ1) && super::img_rpc::METHODS.contains(&m) => {
                let now_ms = chrono::Utc::now().timestamp_millis();
                let (r, decided) =
                    super::img_rpc::call(self.conn, m, p, pid, &self.shared.img_limit, &crate::image_job::jobs_dir(), now_ms, Instant::now(), &crate::image_job::billing_gate);
                if decided {
                    self.shared.bump_changed();
                }
                r.map_err(|e| {
                    reason_code = e.2;
                    e.into()
                })
            }
            // 0.14.0 폰의 허용 확인·질문 답(RELAY §4-11) — `perm1` 을 알린 통로에서만. 답은 PC 화면과 같은 함수(`prompt::answer_by` — 먼저 답한 쪽만,
            // 같은 응답 파일). 자격(설정 켬 ∧ 기기 관리 권한)은 요청마다 다시 본다. 답했으면 다른 폰들에 알리고 PC 화면·배지를 다시 그리게 한다
            m if caps.has(Caps::PERM1) && super::perm_rpc::METHODS.contains(&m) => {
                let now_ms = chrono::Utc::now().timestamp_millis();
                let ready = || crate::must::permit_hook_ready();
                // "항상 허용"(RELAY §4-11-1)은 `perm2` 를 알린 통로에서만 — 자격(설정 · 이 폰의 범위)은 perm_rpc 가 요청마다 다시 본다
                let perm2 = caps.has(Caps::PERM2);
                // [허용하고 모드 바꾸기](RELAY §4-13-2)는 `ctl1` 을 알린 통로에서만 — 자격(세션 설정 켬 ∧ 기기 관리 권한)은 perm_rpc 가 다시 본다
                let ctl1 = caps.has(Caps::CTL1);
                let (r, decided) = super::perm_rpc::call_ext(
                    self.conn,
                    m,
                    p,
                    pid,
                    &self.shared.perm_limit,
                    &super::perm_rpc::dir(),
                    now_ms,
                    Instant::now(),
                    &ready,
                    super::perm_rpc::Ext { perm2, ctl1 },
                );
                if decided {
                    self.shared.bump_changed();
                    self.shared.perm_decided.fetch_add(1, Ordering::SeqCst);
                    let name = super::device(self.conn, pid).map(|d| d.name).unwrap_or_default();
                    let what = super::perm_rpc::decided_text_of(p);
                    self.shared.notify_ui("prompt-phone-decided", json!({"name": name, "op": what}));
                }
                r.map_err(|e| {
                    reason_code = e.2;
                    e.into()
                })
            }
            // 0.14.0 폰의 세션 설정 — 권한 모드·모델·effort 덮어쓰기 보기·바꾸기(RELAY §4-13). `ctl1` 을 알린 통로에서만. 저장·판정은 PC 화면과
            // 같은 함수(`session_ctl`). 자격(설정 켬 ∧ 기기 관리 권한)은 요청마다 다시 본다. 바꿨으면 다른 폰들에 알리고 PC 에 OS 알림
            m if caps.has(Caps::CTL1) && super::ctl_rpc::METHODS.contains(&m) => {
                let (r, changed) = super::ctl_rpc::call(self.conn, m, p, pid, &self.shared.ctl_limit, &super::ctl_rpc::view_real, &crate::session_live::apply, Instant::now());
                if changed {
                    self.shared.bump_changed();
                    let name = super::device(self.conn, pid).map(|d| d.name).unwrap_or_default();
                    self.shared.notify_ui("ctl-phone-set", json!({"name": name, "op": super::ctl_rpc::set_text(p)}));
                }
                r.map_err(|e| {
                    reason_code = e.2;
                    e.into()
                })
            }
            // 0.14.0 폰의 세션 명령 — 대화 압축·비우기와 `/` 목록(RELAY §4-12). `cmd1` 을 알린 통로에서만. 실행은 PC 화면과 같은 함수(`slash::start` —
            // 고정 인자 · 살아 있는 세션 제외). 자격(설정 켬 ∧ 기기 관리 권한)은 요청마다 다시 본다. 시작했으면 다른 폰들에 알리고 PC 에 OS 알림
            m if caps.has(Caps::CMD1) && super::cmd_rpc::METHODS.contains(&m) => {
                let now_ms = chrono::Utc::now().timestamp_millis();
                let (r, started) = super::cmd_rpc::call(
                    self.conn,
                    m,
                    p,
                    pid,
                    &self.shared.cmd_limit,
                    self.shared.slash_env.lock().ok().and_then(|g| g.clone()).unwrap_or_else(crate::slash::real_env),
                    &crate::paths::db_path(),
                    now_ms,
                    Instant::now(),
                );
                if started {
                    self.shared.bump_changed();
                    let name = super::device(self.conn, pid).map(|d| d.name).unwrap_or_default();
                    self.shared.notify_ui("cmd-phone-run", json!({"name": name, "op": super::cmd_rpc::run_text(p["cmd"].as_str().unwrap_or(""))}));
                }
                r.map_err(|e| {
                    reason_code = e.2;
                    e.into()
                })
            }
            // 0.13.0 폰의 작업 위임 허용·거부(RELAY §4-10) — `dlgreq1` 을 알린 통로에서만. 판정은 PC 허용 창과 같은 함수(먼저 답한 쪽만, 쓰기 범위는 거부만)
            m if caps.has(Caps::DLGREQ1) && super::dlg_rpc::METHODS.contains(&m) => {
                let now_ms = chrono::Utc::now().timestamp_millis();
                let (r, decided) = super::dlg_rpc::call(
                    self.conn,
                    m,
                    p,
                    pid,
                    &self.shared.dlg_limit,
                    &crate::delegate_job::jobs_dir(),
                    now_ms,
                    Instant::now(),
                    &crate::delegate_job::gate_for,
                );
                if decided {
                    self.shared.bump_changed();
                }
                r.map_err(|e| {
                    reason_code = e.2;
                    e.into()
                })
            }
            "tag_list" => rpc::tag_list(self.conn, p, &caller),
            "tag_set" => {
                let r = rpc::tag_set(self.conn, p, &caller);
                if r.is_ok() {
                    (self.hooks.on_local_change)(vec![]);
                    self.shared.bump_changed();
                }
                r
            }
            // 0.12.0 기기 관리·승인(새 앱만 부른다 — 권한 규칙은 grants·approve: 기기 관리 권한이 살아 있는 기기만, 낮추기·해제만)
            "devices" => rpc::devices(self.conn, p, &caller),
            "device_set" | "offer_bind" | "env_enroll" => {
                let r = match req["m"].as_str().unwrap_or("") {
                    "device_set" => rpc::device_set(self.conn, self.shared, p, &caller),
                    "offer_bind" => rpc::offer_bind(self.conn, self.shared, p, &caller),
                    _ => rpc::env_enroll(self.conn, self.shared, p, &caller),
                };
                if r.is_ok() {
                    (self.hooks.on_local_change)(vec![]);
                }
                r
            }
            "claim" => {
                let permits = self.shared.permit_check();
                rpc::claim(self.conn, self.shared, p, &caller, &*permits)
            }
            "unpair" => {
                // 다른 해제 경로와 같은 연쇄 규칙 — 이 기기가 들인 기기는 보기만으로 낮추고 PC 확인 대기
                let r = grants::remove_self(self.conn, self.shared, pid).map(|_| json!({})).map_err(|e| ("internal", e));
                if r.is_ok() {
                    if let Ok(i) = self.shared.identity() {
                        self.id = i;
                    }
                    (self.hooks.on_local_change)(vec![]);
                    return (json!({"id": id, "ok": true, "r": {}}), true);
                }
                r
            }
            _ => Err(("unknown_method", "모르는 요청".into())),
        };
        // 진단 기록에는 아는 이름만 — 폰이 보낸 글을 그대로 적지 않는다(줄 끼워 넣기·파일 불리기)
        let m = match req["m"].as_str().unwrap_or("") {
            m @ ("hello" | "sessions" | "chat" | "turn" | "read" | "reply" | "att" | "att_get" | "manage" | "tidy" | "unpair" | "sched_list" | "sched_add" | "sched_edit" | "sched_cancel" | "sched_act" | "sched_warn_off" | "tag_list" | "tag_set"
            | "devices" | "device_set" | "offer_bind" | "claim" | "env_enroll" | "permit_refresh" | "session_list" | "session_tidy" | "session_undo"
            | "voice_transcript" | "usage_get" | "img_requests" | "img_decide" | "dlg_requests" | "dlg_decide" | "prompt_list" | "prompt_decide" | "cmd_list" | "cmd_run") => m,
            _ => "?",
        };
        match res {
            Ok(r) => {
                if m == "att" {
                    diag(&format!("{pid:.8} att 받음 {}B", r["bytes"].as_i64().unwrap_or(0)));
                } else if m == super::voice_rpc::METHOD {
                    // 이름·턴 수·바이트만 — 받아쓰기 글·역할·vid·세션은 적지 않는다
                    diag(&format!("{pid:.8} {}", super::voice_rpc::log_line(p)));
                } else if m == super::img_rpc::DECIDE {
                    // 결정만 — 요청 ID·글·digest 는 적지 않는다
                    diag(&format!("{pid:.8} {}", super::img_rpc::log_line(m, p)));
                } else if m == super::dlg_rpc::DECIDE {
                    diag(&format!("{pid:.8} {}", super::dlg_rpc::log_line(m, p)));
                } else if m == super::perm_rpc::DECIDE {
                    // 결정만 — 요청 ID·인자·답·digest 는 적지 않는다
                    diag(&format!("{pid:.8} {}", super::perm_rpc::log_line(m, p)));
                } else if m == super::cmd_rpc::RUN {
                    // 명령 이름만 — 세션 ID·digest 는 적지 않는다
                    diag(&format!("{pid:.8} {}", super::cmd_rpc::log_line(m, p)));
                } else if m == super::ctl_rpc::SET {
                    // 칸 이름만 — 세션 ID·값은 적지 않는다
                    diag(&format!("{pid:.8} {}", super::ctl_rpc::log_line(m, p)));
                }
                (json!({"id": id, "ok": true, "r": r}), false)
            }
            Err((code, msg)) => {
                diag(&format!("{pid:.8} {m} 실패 {code}: {msg}"));
                let mut frame = json!({"id": id, "ok": false, "err": code, "msg": msg});
                if let Some(rc) = reason_code {
                    frame["reason_code"] = json!(rc);
                }
                (frame, false)
            }
        }
    }

    /// 새 결과 알림 — 계정마다 가장 최근 티켓 하나로. 내용은 싣지 않는다(서버가 고정 문구를 보낸다).
    /// `kind` = 푸시 종류 `k`(sched::PUSH_* 중 하나, 서버가 아는 값만). 옛 서버는 `k` 를 읽지 않고 일반 문구를 보낸다.
    /// 새 서버가 모르는 값이라 400 이면 `k` 없이 한 번 더 — 알림이 통째로 사라지지 않게(RELAY.md §5)
    fn push(&self, kind: Option<&'static str>) {
        if !crate::net_gate::allowed() {
            return;
        }
        let mut by_acct: HashMap<String, (String, String)> = HashMap::new(); // acct → (last_seen, ticket)
        for d in super::devices(self.conn) {
            let Some(t) = d.ticket.clone() else { continue };
            let key = d.acct.clone().unwrap_or_else(|| d.pid.clone());
            let seen = d.last_seen.clone().unwrap_or_default();
            match by_acct.get(&key) {
                Some((s, _)) if *s >= seen => {}
                _ => {
                    by_acct.insert(key, (seen, t));
                }
            }
        }
        if by_acct.is_empty() {
            return;
        }
        let url = format!("https://{}/v1/relay/push", self.host);
        let tickets: Vec<String> = by_acct.into_values().map(|(_, t)| t).collect();
        std::thread::spawn(move || {
            let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(15)).redirects(0).build();
            for t in tickets {
                let body = match kind {
                    Some(k) => json!({"ticket": t, "k": k}),
                    None => json!({"ticket": t}),
                };
                if let Err(ureq::Error::Status(400, _)) = agent.post(&url).send_json(body) {
                    if kind.is_some() {
                        let _ = agent.post(&url).send_json(json!({"ticket": t}));
                    }
                }
            }
        });
    }
}

impl<'a> Runner<'a> {
    /// 이미지 위임 허용 대기 푸시 — 고른 티켓에만 `{"ticket","k","pc"?}`(내용 없음). `pc` = 계정 PC 면 환경 id 의 짧은 해시(폰이 탭 뒤 갈 PC 를 고른다).
    /// 서버가 모르는 종류라 400 이면 **다시 보내지 않는다**(결과 푸시 문구로 바꿔 보내면 뜻이 달라진다)
    fn push_img(&self, kind: &'static str, tickets: Vec<String>) {
        if !crate::net_gate::allowed() {
            return;
        }
        let url = format!("https://{}/v1/relay/push", self.host);
        let pc = super::approve::account_env(self.conn).map(|e| super::img_rpc::pc_tag(&e));
        diag(&format!("이미지 요청 푸시 {kind} {}곳", tickets.len()));
        std::thread::spawn(move || {
            let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(15)).redirects(0).build();
            for t in tickets {
                let mut body = json!({"ticket": t, "k": kind});
                if let Some(pc) = &pc {
                    body["pc"] = json!(pc);
                }
                let _ = agent.post(&url).send_json(body);
            }
        });
    }
}

/// 직접 연결 · 텍스트 전용 · 재전송 중복 방지(설계 r4 §0-1 R3·R6·R12·R16·R17 · §6-5 · §7 · §8)
impl<'a> Runner<'a> {
    fn gate(&self) -> Arc<dyn p2p::DeviceGate> {
        self.shared.net.lock().map(|n| n.gate.clone()).unwrap_or_else(|_| Arc::new(p2p::GrantGate))
    }

    fn origin(&self, pid: &str) -> Origin {
        self.gate().origin(self.conn, pid)
    }

    /// `p2p_enabled()`(§7-8) — 이 기기와 지금 직접 연결을 쓸 수 있나
    fn direct_enabled(&self, pid: &str) -> bool {
        let server_ok = self.shared.net.lock().map(|n| n.server.direct_ok()).unwrap_or(false);
        p2p::p2p_enabled(self.conn, server_ok, &*self.gate(), pid)
    }

    /// 이 PC 가 그 기기에 알리는 능력(caps 를 보낸 클라이언트에게만 싣는다). `p2p1` 은 `p2p_enabled()` 가 참일 때만.
    /// `sess1`(세션 목록·정리 — RELAY §4-6)·`voice1`(음성 받아쓰기 — §4-7)·`usage1`(구독 사용량 — §4-8)은 **그 클라이언트가 알렸을 때만** 되돌려 알린다 — 알리지 않은 클라이언트의
    /// 응답은 예전 바이트 그대로
    fn pc_caps(&self, pid: &str, client: Caps) -> Caps {
        let mut c = Caps::XID1;
        if self.origin(pid) == Origin::Account {
            c = c.with(Caps::RELAY_TEXT1);
        }
        if self.direct_enabled(pid) {
            c = c.with(Caps::P2P1);
        }
        if client.has(Caps::SESS1) {
            c = c.with(Caps::SESS1);
        }
        // 음성 대화 받아쓰기(RELAY §4-7): 알린 클라이언트에게만 · 설정 켜짐 · 그 기기의 실효 답 보내기(폰은 이것이 있을 때만 보낸다)
        if client.has(Caps::VOICE1) && crate::voice::accepting(self.conn) && device(self.conn, pid).is_some_and(|d| d.can_reply) {
            c = c.with(Caps::VOICE1);
        }
        // 구독 사용량 보기(RELAY §4-8): 알린 클라이언트에게만 · PC 설정 "사용량 표시" ∧ "폰에도 보이기"
        if client.has(Caps::USAGE1) && crate::usage::phone(self.conn) {
            c = c.with(Caps::USAGE1);
        }
        // 이미지 위임 허용·거부(RELAY §4-9): 알린 클라이언트에게만 · PC 설정 "폰에서도 허용·거부" ∧ 그 기기의 기기 관리 권한(`grants::approve_ok`).
        // 알렸는지는 푸시 대상 고르기를 위해 적어 둔다(옛 폰 앱에는 할 수 없는 알림을 보내지 않는다)
        super::img_rpc::note_caps(self.conn, pid, client.has(Caps::IMGREQ1));
        if client.has(Caps::IMGREQ1) && super::img_rpc::eligible(self.conn, pid) {
            c = c.with(Caps::IMGREQ1);
        }
        // 작업 위임 허용·거부(RELAY §4-10): 알린 클라이언트에게만 · PC 설정 "작업 위임 폰에서도 허용·거부" ∧ 그 기기의 기기 관리 권한
        super::dlg_rpc::note_caps(self.conn, pid, client.has(Caps::DLGREQ1));
        if client.has(Caps::DLGREQ1) && super::dlg_rpc::eligible(self.conn, pid) {
            c = c.with(Caps::DLGREQ1);
        }
        // 허용 확인·질문 답(RELAY §4-11): 알린 클라이언트에게만 · PC 설정 "폰에서도 허용 확인 받기"(기본 켬) ∧ 그 기기의 기기 관리 권한
        super::perm_rpc::note_caps(self.conn, pid, client.has(Caps::PERM1));
        if client.has(Caps::PERM1) && super::perm_rpc::eligible(self.conn, pid) {
            c = c.with(Caps::PERM1);
        }
        // "항상 허용"(RELAY §4-11-1): perm1 위의 가산 — 알린 클라이언트에게만 · perm1 자격 ∧ 설정 "'항상 허용' 선택지 보이기" ∧ 그 폰의 범위가 끔이 아님
        if client.has(Caps::PERM1) && client.has(Caps::PERM2) && super::perm_rpc::always_eligible(self.conn, pid) {
            c = c.with(Caps::PERM2);
        }
        // 세션 명령 — 대화 압축·비우기(RELAY §4-12): 알린 클라이언트에게만 · PC 설정 "폰에서 대화 압축·비우기 받기"(기본 켬) ∧ 그 기기의 기기 관리 권한
        if client.has(Caps::CMD1) && super::cmd_rpc::eligible(self.conn, pid) {
            c = c.with(Caps::CMD1);
        }
        // 세션 설정 — 모드·모델·effort(RELAY §4-13): 알린 클라이언트에게만 · PC 설정 "폰에서 세션 설정 바꾸기 받기"(기본 켬) ∧ 그 기기의 기기 관리 권한
        if client.has(Caps::CTL1) && super::ctl_rpc::eligible(self.conn, pid) {
            c = c.with(Caps::CTL1);
        }
        c.with(account_caps(self.conn, pid))
    }

    fn relay_caps(&self, relay_ch: i64, pid: &str) -> Option<Caps> {
        match self.chans.get(&relay_ch) {
            Some(Chan::Ready { pid: p, link, .. }) if p == pid => link.caps,
            _ => None,
        }
    }

    fn has_attempts(&self) -> bool {
        self.shared.net.lock().map(|n| !n.attempts.is_empty()).unwrap_or(false)
    }

    /// 기기의 지금 권한(답·예약·관리) — 직접 통로가 열린 뒤 내려가면 직접 통로를 닫는다(R6)
    fn level_of(&self, pid: &str) -> Option<(bool, bool, bool)> {
        device(self.conn, pid).map(|d| (d.can_reply, d.can_schedule, d.can_manage))
    }

    /// 통로의 경로·능력에 따라 요청을 처리한다. 옛 폰(caps 없음)·QR 기기는 `call` 과 같은 결과다.
    fn call_link(&mut self, ch: i64, pid: &str, req: &Value, link: &Link) -> (Value, bool) {
        let m = req["m"].as_str().unwrap_or("");
        let id = req["id"].clone();
        let direct = link.path != Path::Relay;
        if direct && m == "ping" {
            return (json!({"id": id, "ok": true, "r": {}}), false); // 직접 통로 생존 확인(무수신 30초 판정에 활동으로 센다 — R12)
        }
        if link.caps().has(Caps::P2P1) && matches!(m, "p2p_offer" | "p2p_cand" | "p2p_close") {
            let p = &req["p"];
            let r = if !self.direct_enabled(pid) {
                // 꺼져 있으면 모든 진입점이 같은 답 — 소켓·PeerConnection 을 만들기 전에(§7-8, D-6).
                // 남은 시도는 `direct_tick` 이 꺼짐을 보고 멈춘다
                Err(("p2p_off", "직접 연결이 꺼져 있음".into()))
            } else {
                match m {
                    "p2p_offer" if !direct => self.p2p_offer(ch, pid, p),
                    "p2p_cand" if !direct => self.p2p_cand(pid, p),
                    "p2p_close" => self.p2p_close(pid, p),
                    _ => Err(("bad_request", "중계 통로에서만".into())),
                }
            };
            return envelope(id, m, pid, r);
        }
        // 텍스트 전용(R16): 계정 기기의 중계 통로는 caps 와 무관하게 첨부를 막는다 · 계정 경로(`open{via:"env"}`)로 열린 통로는
        // 기기 출처와 무관하게 막는다(낮추기 신호로만). QR 기기가 QR 경로로 오면 그대로(옛 동작)
        if !direct && matches!(m, "att" | "att_get") && (self.origin(pid) == Origin::Account || self.via_env(ch)) {
            diag(&format!("{pid:.8} {m} 거절: 중계는 텍스트만"));
            // 화면(기기 목록) 안내용 기록만 — 판정은 위에서 끝났다
            if let Ok(mut n) = self.shared.net.lock() {
                n.paths.note_blocked(pid, m);
            }
            return (relay_blocked(&id), false);
        }
        // 재전송 중복 방지(xid1, §7-6): 같은 (기기, x, 메서드, 요청 본문 digest) 는 처음 성공 응답을 돌려준다 — 직접 통로에서 응답을 잃고 중계로
        // 같은 요청을 다시 보내도 한 번만. 같은 x 라도 본문이 다르면 새로 처리한다(다른 허가증은 새로 검증).
        // 상태를 바꾸는 메서드의 작은 성공 응답만 기억한다(읽기·첨부 받기·큰 응답은 다시 처리)
        // 세션 정리 미리보기(`session_tidy {dry}`)는 읽기라 기억하지 않는다(실행·되돌리기만 — RELAY §4-6)
        let x = if link.caps().has(Caps::XID1) && XidCache::cacheable(m) && !super::sess_rpc::read_only(m, &req["p"]) {
            XidCache::valid(&req["x"]).map(str::to_string)
        } else {
            None
        };
        let d = XidCache::digest(&req["p"]);
        if let Some(x) = &x {
            if let Some(mut cached) = self.shared.net.lock().ok().and_then(|mut n| n.xid.get(pid, x, m, &d)) {
                cached["id"] = id;
                return (cached, false);
            }
        }
        let (resp, close) = self.call_on(pid, req, direct, link.caps());
        if let Some(x) = x {
            if resp["ok"] == true {
                let (entry_max, device_max) = p2p::xid_limits(self.conn);
                if let Ok(mut n) = self.shared.net.lock() {
                    n.xid.put(pid, &x, m, d, resp.clone(), entry_max, device_max);
                }
            }
        }
        (resp, close)
    }

    /// 서버가 계정 경로(`open{via:"env"}`)로 연 중계 통로인가 — 텍스트 전용의 **낮추기 신호로만** 쓴다. 확인할 수 없으면 참(안전 쪽)
    fn via_env(&self, ch: i64) -> bool {
        !is_direct(ch) && self.shared.net.lock().map(|n| n.env_chans.contains(&ch)).unwrap_or(true)
    }

    /// 중계 송신 대기열이 설정값을 넘어 새 요청을 `busy` 로 돌릴까. 인사·허가증 재확인·연결 끊기·직접 연결 신호(직접 통로로 옮겨
    /// 중계를 덜어 준다)는 늘 받는다
    fn relay_congested(&self, req: &Value) -> bool {
        if matches!(req["m"].as_str().unwrap_or(""), "hello" | "permit_refresh" | "unpair" | "p2p_offer" | "p2p_cand" | "p2p_close" | "ping") {
            return false;
        }
        let backlog = self.shared.net.lock().map(|n| n.relay_backlog).unwrap_or(0);
        backlog > 0 && backlog >= p2p::relay_queue_limits(self.conn).0
    }

    /// `p2p_offer` — 꺼져 있으면 **소켓·PeerConnection 을 만들기 전에** `p2p_off`(§7-8, D-6)
    fn p2p_offer(&mut self, ch: i64, pid: &str, p: &Value) -> rpc::RpcResult {
        if !self.direct_enabled(pid) {
            return Err(("p2p_off", "직접 연결이 꺼져 있음".into()));
        }
        self.p2p_start(ch, pid, p)
    }

    #[cfg(not(feature = "p2p"))]
    fn p2p_start(&mut self, _ch: i64, _pid: &str, _p: &Value) -> rpc::RpcResult {
        Err(("p2p_off", "직접 연결이 꺼져 있음".into()))
    }

    #[cfg(feature = "p2p")]
    fn p2p_start(&mut self, ch: i64, pid: &str, p: &Value) -> rpc::RpcResult {
        let bad = |w: &str| ("bad_request", w.to_string());
        let sid = p["sid"].as_str().unwrap_or("");
        if !p2p::check_sid(sid) || p["v"].as_i64() != Some(1) {
            return Err(bad("sid/v"));
        }
        let lan = p["lan"].as_bool() == Some(true) && p2p::lan_enabled(self.conn);
        let sdp = p2p::check_sdp(p["sdp"].as_str().unwrap_or(""), lan).map_err(bad)?;
        let (max_send, chunk) = p2p::send_plan(p2p::sdp_max_message_size(&sdp)).ok_or_else(|| bad("max-message-size"))?;
        let inbound = self.shared.inbound().ok_or(("internal", "중계 연결 없음".to_string()))?;
        let stun = p2p::engine::stun_for(&self.env);
        let mut n = self.shared.net.lock().map_err(|_| ("internal", "잠금".to_string()))?;
        let now_ms = n.t0.elapsed().as_millis() as u64;
        n.adm.admit(now_ms, pid, sid).map_err(|r| (r.code(), "직접 연결 시도 한도".to_string()))?;
        let key = super::transport::DIRECT_BASE + n.next_direct as i64;
        n.next_direct = n.next_direct.wrapping_add(1).max(1);
        let loopback = n.loopback_ok();
        let cfg = p2p::engine::EngineCfg { lan, stun: if loopback { vec![] } else { stun }, timers: n.timers.clone(), loopback };
        let meta = DirectMeta { sid: sid.to_string(), pid: pid.to_string(), relay_ch: ch, lan, chunk };
        let ctl = p2p::engine::start(p2p::engine::AttemptReq { meta, key, offer_sdp: sdp, max_send }, cfg, inbound, n.stats.clone());
        n.attempts.insert(sid.to_string(), p2p::Attempt { pid: pid.to_string(), relay_ch: ch, lan, key, hello_used: false, cands: 0, ctl });
        diag(&format!("{pid:.8} 직접 연결 시도 받음"));
        Ok(json!({"sid": sid}))
    }

    fn p2p_cand(&mut self, pid: &str, p: &Value) -> rpc::RpcResult {
        let sid = p["sid"].as_str().unwrap_or("");
        let c: Vec<String> = match p["c"].as_array() {
            Some(a) => a.iter().filter_map(|x| x.as_str().map(String::from)).collect(),
            None => vec![],
        };
        let mut n = self.shared.net.lock().map_err(|_| ("internal", "잠금".to_string()))?;
        let loopback = n.loopback_ok();
        let Some(a) = n.attempts.get_mut(sid).filter(|a| a.pid == pid) else { return Err(("not_found", "시도 없음".into())) };
        let (keep, _) = p2p::filter_cands_with(&c, a.lan, loopback).map_err(|e| ("bad_request", e.to_string()))?;
        a.cands += c.len();
        if a.cands > p2p::CAND_PER_ATTEMPT {
            return Err(("bad_request", "후보가 너무 많음".into()));
        }
        for line in keep {
            a.add_cand(line);
        }
        Ok(json!({}))
    }

    /// 클라이언트가 닫음(반쪽 열림 정리 포함 — §7-5). 모르는 sid 도 성공(멱등)
    fn p2p_close(&mut self, pid: &str, p: &Value) -> rpc::RpcResult {
        let sid = p["sid"].as_str().unwrap_or("");
        let why = p["why"].as_str().and_then(CloseWhy::parse).unwrap_or(CloseWhy::Bye);
        let mut killed = false;
        if let Ok(n) = self.shared.net.lock() {
            if let Some(a) = n.attempts.get(sid).filter(|a| a.pid == pid) {
                a.kill(why, false);
                killed = true;
            }
        }
        // 누가 끊었는지 진단 기록에 가른다(PC 의 ICE 실패도 같은 "직접 통로 닫힘: failed" 로 남는다) — 사유 코드만
        if killed {
            diag(&format!("{pid:.8} 폰이 직접 통로를 닫음: {}", why.as_str()));
        }
        Ok(json!({}))
    }

    /// 직접 통로의 `hello{p2p_sid}`(§6-5, R6) — 허가증을 싣지 않는다. 그 sid 의 offer 가 같은 기기의 중계 통로에서 왔고(인증 승계)
    /// 아직 쓰지 않았으며(1회용), 계정 기기면 마지막 허가증 확인이 16분 안이어야 한다(R3). 응답은 중계 hello 와 같은 모양.
    fn direct_hello(&mut self, pid: &str, req: &Value, link: &Link) -> (Value, bool) {
        let id = req["id"].clone();
        let deny = |code: &str, msg: &str| (json!({"id": id.clone(), "ok": false, "err": code, "msg": msg}), true);
        let sid = link.sid.as_deref().unwrap_or("");
        if sid.is_empty() || req["p"]["p2p_sid"].as_str() != Some(sid) {
            return deny("permit", "p2p_sid");
        }
        // (1) 그 sid 의 offer 가 **같은 pid 의, 지금도 열려 인사를 마친** 중계 통로에서 왔다(인증 승계) · 1회용
        let same_pid_relay = match self.shared.net.lock() {
            Ok(mut n) => match n.attempts.get_mut(sid) {
                Some(a) if a.pid == pid && !a.hello_used && matches!(self.chans.get(&a.relay_ch), Some(Chan::Ready { pid: p, greeted: true, .. }) if p == pid) => {
                    a.hello_used = true;
                    true
                }
                _ => false,
            },
            Err(_) => false,
        };
        if !same_pid_relay {
            return deny("permit", "p2p_sid");
        }
        if !self.direct_enabled(pid) {
            return deny("p2p_off", "직접 연결이 꺼져 있음");
        }
        // (2) 계정 기기는 허가증 16분 안·보류 아님·계정 일치(`grants::direct_hello_ok` — GrantGate)
        if !self.gate().direct_fresh(self.conn, pid) {
            return deny("permit", "허가증을 새로 받아 주세요");
        }
        // 계정 대조는 그 중계 통로에서 이미 통과했다 — 묶인 표지를 그대로 실어 같은 hello 처리(마지막 접속 시각 갱신)
        let p = match device(self.conn, pid).and_then(|d| d.acct) {
            Some(a) => json!({"acct": a}),
            None => json!({}),
        };
        self.call_on(pid, &json!({"id": id, "m": "hello", "p": p}), true, Caps::default())
    }

    fn on_ready(&mut self, v: &Value, relay: &mut dyn RelaySink, direct: &mut HashMap<i64, DirectEntry>) -> Result<(), String> {
        let info = super::transport::ServerInfo::from_ready(v, chrono::Utc::now().timestamp());
        // 허가증 시계는 서버 시각으로 맞춘다(`ready.now` 는 env host 에만 온다 — 없으면 앞 값 그대로)
        self.shared.permit_check().observe_server_time(info.offset_s);
        // env 묶음 = 서버 `ready.env` ∧ **이 PC 가 로컬로 가진 환경 id(묶인 계정까지)와 같음**(R17 — 서버는 끄기만). 다르거나 로컬 값이
        // 없으면 묶이지 않은 것으로 내리고 이유를 남긴다 — `p2p_enabled` 가 보는 서버 쪽 조건(`direct_ok`)이 함께 꺼진다
        let local = if p2p::local_env_bound(self.conn) { approve::account_env(self.conn) } else { None };
        let hold = super::transport::env_hold_of(v, local.as_deref());
        if let Ok(mut n) = self.shared.net.lock() {
            n.server = info;
            n.env_hold = None;
            if let Some(why) = hold {
                n.lower_env(why);
            }
        }
        if let Some(why @ ("no_local_env" | "env_mismatch")) = hold {
            diag(&format!("서버 ready 의 env 묶음을 받지 않음({why}) — 직접 연결 꺼짐"));
        }
        // 계정 상태(정지·붐빔·해제)·요금제 알림 — 낮추기·안내만(env 가 이 PC 의 것이 아니면 env 묶음을 내린다)
        if let Some(a) = self.shared.account() {
            a.on_ready(self.shared, self.conn, v);
        }
        let ok = self.shared.net.lock().map(|n| n.server.direct_ok()).unwrap_or(false);
        if !ok {
            self.shut_direct(relay, direct, CloseWhy::Off)?;
        }
        Ok(())
    }

    /// 서버 힌트(§6-1 — 낮추기·멈춤에만 쓴다, 올리기 없음): `p2p_off` 킬 스위치 · `client_revoked{cid}`·`env_removed` → 기기 보류(R2 —
    /// 지우지 않고 멈춤, 열린 통로는 `dropped` 로 곧바로 닫힌다). `cap_changed` 등 나머지는 다음 허가증이 낮춘다
    fn on_note(&mut self, v: &Value, relay: &mut dyn RelaySink, direct: &mut HashMap<i64, DirectEntry>) -> Result<(), String> {
        match v["k"].as_str() {
            Some("p2p_off") => {
                if let Ok(mut n) = self.shared.net.lock() {
                    n.server.p2p_ok = false;
                }
                diag("서버가 직접 연결을 끔");
                self.shut_direct(relay, direct, CloseWhy::Off)?;
            }
            Some("client_revoked") => {
                if let Some(cid) = v["cid"].as_str().filter(|c| c.len() <= 64) {
                    if grants::hold_by_cid(self.conn, self.shared, cid, grants::HoldCause::ClientRevoked).is_some() {
                        diag("서버가 계정 기기 하나를 해제함 — 보류");
                    }
                }
            }
            Some("env_removed") => {
                let n = grants::hold_all_account(self.conn, self.shared).len();
                diag(&format!("서버가 이 PC 를 계정에서 뺌 — 계정 기기 {n}대 보류"));
                if let Some(a) = self.shared.account() {
                    a.on_note(self.shared, self.conn, "env_removed");
                }
            }
            // 정지·다시 켜짐은 상태·안내만(다시 켜짐이면 0~5초 흩은 뒤 다시 붙어 host 를 다시 보내 인증 몫으로 옮긴다 — 권한은 다음 허가증이 정한다,
            // 서버 신호라 사람의 다시 붙기처럼 곧바로가 아니다 — `Account::rebind_due`).
            // cap_changed 는 다음 허가증이 낮춘다(여기서 올리는 일은 없다)
            Some(k @ ("env_suspended" | "env_reactivated")) => {
                diag(&format!("서버 알림 {k}"));
                if let Some(a) = self.shared.account() {
                    a.on_note(self.shared, self.conn, k);
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// 계정 기기의 허가증(connect) 검증 → 결과 기록(`grants::record_permit_ok`). 검증 자체는 `Shared::permit_check`
    /// (계정 연결 — 지금 기본은 모두 거절). 허가증 계정 = PC 가 묶인 계정 = 기기에 남은 검증된 계정이어야 하고, cid 도 같아야 한다.
    /// 성공해도 보류는 풀지 않는다(R2) — 보류·계정 기기 접속 끔이면 거절
    fn connect_permit(&self, pid: &str, dev: &super::Device, p: &Value) -> Result<(), String> {
        let raw = p["permit"].as_str().ok_or("계정 허가증이 필요합니다")?;
        let remote: [u8; 32] = unhex(&dev.phone_pub).and_then(|v| v.try_into().ok()).ok_or("기기 키 형식")?;
        let g = grants::load(self.conn, pid).ok_or("기기 없음")?;
        let info = self.shared.permit_check().check(raw, Purpose::Connect, &remote, g.cid.as_deref())?;
        if grants::bound_acct(self.conn).as_deref() != Some(info.acct.as_str()) || g.permit_acct.as_deref().is_some_and(|a| a != info.acct) {
            return Err("이 PC 의 계정이 아닌 허가증입니다".into());
        }
        if g.cid.as_deref() != Some(info.cid.as_str()) {
            return Err("허가증의 기기가 다릅니다".into());
        }
        let now = chrono::Utc::now();
        grants::record_permit_ok(self.conn, pid, info.cap, info.p2p, &info.acct, now)?;
        let g = grants::load(self.conn, pid).ok_or("기기 없음")?;
        if grants::must_close(self.conn, &g, now) {
            return Err(if g.server_hold { grants::SERVER_REVOKED_NOTE } else { "PC 에서 계정 기기 접속을 꺼 두었습니다" }.into());
        }
        Ok(())
    }

    /// 직접 통로·진행 중 시도를 모두 닫는다(중계 통로는 그대로 — 클라이언트는 S7 → 중계)
    fn shut_direct(&mut self, relay: &mut dyn RelaySink, direct: &mut HashMap<i64, DirectEntry>, why: CloseWhy) -> Result<(), String> {
        let keys: Vec<i64> = direct.keys().copied().collect();
        for k in keys {
            self.close_chan(relay, direct, k, why)?;
        }
        if let Ok(n) = self.shared.net.lock() {
            for a in n.attempts.values() {
                a.kill(why, true);
            }
        }
        Ok(())
    }

    /// 중계 연결이 끝남 — 직접 통로도 닫는다(다시 붙은 중계에서 클라이언트가 새로 승격)
    fn end_direct(&mut self, direct: &mut HashMap<i64, DirectEntry>) {
        for (k, e) in direct.drain() {
            e.tx.close(CloseWhy::Bye);
            self.chans.remove(&k);
        }
        let mut offline = false;
        if let Ok(mut n) = self.shared.net.lock() {
            let sids: Vec<String> = n.attempts.keys().cloned().collect();
            for s in sids {
                if let Some(a) = n.attempts.remove(&s) {
                    a.kill(CloseWhy::Bye, false);
                }
                n.adm.release(&s);
            }
            offline = n.paths.all_offline();
            n.server = Default::default();
            n.env_hold = None;
            n.env_chans.clear();
            n.relay_backlog = 0;
            n.draining.clear();
        }
        // 경로가 끊김으로 바뀌었다 — 권한 미러(표시용 path)를 깨운다(망 잠금 밖에서)
        if offline {
            self.shared.poke_mirror();
        }
    }

    fn on_direct_open(&mut self, key: i64, tx: Arc<dyn FrameTx>, meta: DirectMeta, direct: &mut HashMap<i64, DirectEntry>) {
        let known = self.shared.net.lock().map(|n| n.attempts.get(&meta.sid).is_some_and(|a| a.pid == meta.pid && a.key == key)).unwrap_or(false);
        if !known || !self.direct_enabled(&meta.pid) {
            tx.close(CloseWhy::Off);
            return;
        }
        let lan_pair = matches!(tx.path(), Path::Direct { lan: true });
        direct.insert(key, DirectEntry { tx, pid: meta.pid.clone(), last_rx: Instant::now(), level: self.level_of(&meta.pid) });
        self.chans.insert(key, Chan::DirectAwait { since: Instant::now(), meta, lan_pair });
    }

    fn on_direct_frame(&mut self, relay: &mut dyn RelaySink, direct: &mut HashMap<i64, DirectEntry>, key: i64, bytes: &[u8]) -> Result<(), String> {
        let Some(e) = direct.get_mut(&key) else { return Ok(()) };
        e.last_rx = Instant::now(); // ping 도 활동(R12)
        match self.on_data(key, bytes) {
            Ok(frames) => {
                self.emit(relay, direct, key, frames)?;
                for c in std::mem::take(&mut self.closing) {
                    self.close_chan(relay, direct, c, CloseWhy::Bye)?;
                }
                Ok(())
            }
            Err(err) => {
                diag(&format!("직접 통로 오류로 닫음: {err}"));
                self.close_chan(relay, direct, key, CloseWhy::Failed)
            }
        }
    }

    /// 엔진이 만든 `p2p_answer`·`p2p_cand`·`p2p_close` 를 그 기기의 중계 Noise 통로 안으로(서버는 SDP·후보를 보지 못한다)
    fn on_signal(&mut self, relay: &mut dyn RelaySink, relay_ch: i64, pid: &str, msg: &Value) -> Result<(), String> {
        let frames = match self.chans.get_mut(&relay_ch) {
            Some(Chan::Ready { sess, pid: p, greeted: true, link, .. }) if p == pid => sess.seal_chunked(msg.to_string().as_bytes(), link.chunk).ok(),
            _ => None,
        };
        for f in frames.unwrap_or_default() {
            self.send_d(relay, relay_ch, &f)?;
        }
        Ok(())
    }

    /// 직접 통로 점검 — 무수신 30초(쉬는 중 ping 10초 × 3, 반쪽 열림 정리 §7-5) · `p2p_enabled()` 거짓(설정·킬 스위치·허가증·보류) ·
    /// 계정 기기의 허가증 16분 초과(R3) · 기기 해제·권한 낮추기(R6) → 즉시 닫는다
    fn direct_tick(&mut self, relay: &mut dyn RelaySink, direct: &mut HashMap<i64, DirectEntry>) -> Result<(), String> {
        let idle = self.shared.net.lock().map(|n| n.timers.direct_idle).unwrap_or(Duration::from_secs(30));
        let gate = self.gate();
        let mut close = Vec::new();
        for (k, e) in direct.iter() {
            let now_level = self.level_of(&e.pid);
            let lowered = match (e.level, now_level) {
                (Some((r0, s0, m0)), Some((r1, s1, m1))) => (r0 && !r1) || (s0 && !s1) || (m0 && !m1),
                _ => true, // 기기가 없어짐
            };
            let why = if e.last_rx.elapsed() > idle {
                Some(CloseWhy::Timeout)
            } else if lowered || !self.direct_enabled(&e.pid) || !gate.direct_fresh(self.conn, &e.pid) {
                Some(CloseWhy::Off)
            } else {
                None
            };
            if let Some(w) = why {
                close.push((*k, w));
            }
        }
        for (k, w) in close {
            diag(&format!("직접 통로 닫음: {}", w.as_str()));
            self.close_chan(relay, direct, k, w)?;
        }
        // 아직 열리지 않은 시도도 꺼졌으면 멈춘다. 정상 종료 중인 시도(스스로 해제한 기기 — 응답 송신, 최대 2초)는 기기 조건을 보지 않고
        // 킬 스위치(PC 설정·서버·env 묶음 — `p2p::p2p_on`)만 본다
        let (pending, server_ok): (Vec<(String, String, bool)>, bool) = self
            .shared
            .net
            .lock()
            .map(|n| (n.attempts.iter().map(|(s, a)| (s.clone(), a.pid.clone(), n.draining(a.key))).collect(), n.server.direct_ok()))
            .unwrap_or_default();
        let switch_on = p2p::p2p_on(self.conn, server_ok);
        for (sid, pid, draining) in pending {
            let off = if draining { !switch_on } else { !self.direct_enabled(&pid) };
            if off {
                if let Ok(n) = self.shared.net.lock() {
                    if let Some(a) = n.attempts.get(&sid) {
                        a.kill(CloseWhy::Off, true);
                    }
                }
            }
        }
        Ok(())
    }
}

/// rpc 결과 → 응답 봉투(새 메서드용 — 진단 기록에는 이름·코드만)
fn envelope(id: Value, m: &str, pid: &str, r: rpc::RpcResult) -> (Value, bool) {
    match r {
        Ok(v) => (json!({"id": id, "ok": true, "r": v}), false),
        Err((code, msg)) => {
            diag(&format!("{pid:.8} {m} 실패 {code}"));
            (json!({"id": id, "ok": false, "err": code, "msg": msg}), false)
        }
    }
}

/// 텍스트 전용 중계의 거절(계정 기기에만 — 옛 폰·QR 기기는 받지 않는 코드). 봉투 필드는 그대로, `need` 를 더한다
/// 계정·승인 능력(설계 §6-7) — 그 기기가 **지금** 부를 수 있는 것만 알린다(알림은 판정이 아니다 — rpc 가 부를 때마다 다시 본다).
/// `permit1` 이 PC 가 계정에 묶여 허가증을 검증한다(계정 기기 접속 켬 — `permit_refresh`·허가증 실린 hello) · `claim1` QR 기기를 계정
/// 기기로 바꿀 수 있다(계정 PC) 또는 기기 관리 권한 기기가 폰 경유 등록(`env_enroll`)을 보낼 수 있다 · `admin1` 기기 관리 권한이
/// 살아 있다(`devices`·`device_set`) · `offer2` 그에 더해 계정 PC 이고 원격으로 새 기기 들이기(`remote.link`)가 켜져 있다(`offer_bind`)
fn account_caps(conn: &Connection, pid: &str) -> Caps {
    // 보류된 기기는 아무것도 못 한다 — 알리지도 않는다
    let Some(g) = grants::load(conn, pid).filter(|g| !g.server_hold) else { return Caps::default() };
    // 계정 PC 판정은 직접 연결의 env 묶음 PC 쪽 조건과 같은 한 곳(`p2p::local_env_bound` — 환경 id ∧ 묶인 계정)
    let acct_pc = p2p::local_env_bound(conn);
    let admin = grants::approve_ok(conn, &g);
    let mut c = Caps::default();
    if acct_pc && grants::switch_on(conn, grants::ACCOUNT_SWITCH) {
        c = c.with(Caps::PERMIT1);
    }
    if (acct_pc && g.origin == Origin::Qr && g.cid.is_none()) || admin {
        c = c.with(Caps::CLAIM1);
    }
    if admin {
        c = c.with(Caps::ADMIN1);
        if acct_pc && grants::switch_on(conn, grants::LINK_SWITCH) {
            c = c.with(Caps::OFFER2);
        }
    }
    c
}

fn relay_blocked(id: &Value) -> Value {
    json!({"id": id, "ok": false, "err": p2p::RELAY_ATT_BLOCKED, "msg": p2p::RELAY_ATT_MSG, "need": "direct"})
}

fn ticket_of(p: &Value) -> Option<String> {
    p["ticket"].as_str().filter(|t| t.starts_with("pt1.") && t.len() <= 512 && t.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))).map(str::to_string)
}

fn acct_of(p: &Value) -> Option<String> {
    p["acct"].as_str().filter(|a| a.len() == 16 && a.chars().all(|c| c.is_ascii_hexdigit())).map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::relay::crypto::tests::TestInitiator;
    use crate::relay::crypto::generate_keypair;

    /// 트레이의 끊김 유예는 중계가 정상(off·online)에서 벗어난 순간부터 잰다 — 그 순간을 단조 시각으로 남기고,
    /// 붙는 중·오류를 오가는 동안은 처음 벗어난 시각을 지키며, 다시 정상이면 지운다
    #[test]
    fn status_keeps_monotonic_time_link_left_ok() {
        let shared = Shared::new();
        assert_eq!(shared.status.lock().unwrap().down_since, None);
        set_status(&shared, "online", None, 1);
        assert_eq!(shared.status.lock().unwrap().down_since, None);
        let before = Instant::now();
        set_status(&shared, "connecting", None, 0);
        let left = shared.status.lock().unwrap().down_since.expect("벗어난 시각이 없다");
        assert!(left >= before && left <= Instant::now());
        std::thread::sleep(Duration::from_millis(5));
        set_status(&shared, "error", Some("x".into()), 0);
        set_status(&shared, "connecting", None, 0);
        assert_eq!(shared.status.lock().unwrap().down_since, Some(left), "다시 붙는 중에 유예가 새로 시작됨");
        set_status(&shared, "online", None, 1);
        assert_eq!(shared.status.lock().unwrap().down_since, None);
        set_status(&shared, "upgrade", Some("업데이트".into()), 0);
        assert!(shared.status.lock().unwrap().down_since.is_some());
        set_status(&shared, "off", None, 0);
        assert_eq!(shared.status.lock().unwrap().down_since, None);
        // 화면에 가는 상태(JSON)에는 단조 시각을 싣지 않는다
        let v = serde_json::to_value(&*shared.status.lock().unwrap()).unwrap();
        assert!(v.get("down_since").is_none(), "{v}");
    }

    fn setup() -> (Arc<Shared>, Connection, Identity) {
        let c = Connection::open_in_memory().unwrap();
        db::migrate(&c).unwrap();
        let kp = generate_keypair().unwrap();
        let id = Identity { key: kp.private, public: kp.public, secret: [9u8; 32], psks: HashMap::new() };
        let shared = Shared::new();
        shared.set_identity_for_test(id.clone());
        (shared, c, id)
    }

    fn first(mode: u8, pid: &[u8; 16], m1: &[u8]) -> Vec<u8> {
        let mut f = vec![mode];
        f.extend_from_slice(pid);
        f.extend_from_slice(m1);
        f
    }

    /// 페어링 → 허용 → 같은 통로로 RPC → 연결 모드로 다시 붙기까지 (네트워크 없이 Runner 만)
    #[test]
    fn pair_approve_then_connect() {
        let (shared, conn, id) = setup();
        let hooks = Hooks { on_pair_request: Box::new(|_, _| {}), on_local_change: Box::new(|_| {}) };
        let mut r = Runner { shared: &shared, conn: &conn, hooks: &hooks, host: crate::relay::TEST_HOST, env: crate::relay::TEST_ENV.into(), name: "PC", version: "t", id: id.clone(), chans: HashMap::new(), closing: Vec::new(), sent: VecDeque::new(), watch: Watch::default() };
        let uri = super::super::new_offer(&shared, crate::relay::TEST_ENV, &id);
        let s: [u8; 32] = unb64(uri.split("&s=").nth(1).unwrap()).unwrap().try_into().unwrap();
        let phone = generate_keypair().unwrap();

        // 핸드셰이크
        r.chans.insert(1, Chan::Await { since: Instant::now() });
        let mut ini = TestInitiator::new(&phone.private, &id.public, &s, MODE_PAIR, &[0u8; 16], None);
        let m2 = r.on_data(1, &first(MODE_PAIR, &[0u8; 16], &ini.first())).unwrap();
        let mut ps = ini.finish(&m2[0]).unwrap();
        // hello → 허용 대기
        let hello = ps.seal(br#"{"id":1,"m":"hello","p":{"name":"iPhone","ticket":"pt1.abc","acct":"0123456789abcdef"}}"#).unwrap();
        assert!(r.on_data(1, &hello[0]).unwrap().is_empty());
        assert!(shared.offer.lock().unwrap().as_ref().unwrap().used);
        assert!(r.pairing_tick().is_empty());
        shared.pending.lock().unwrap().as_mut().unwrap().decision = Some((true, false));
        let out = r.pairing_tick();
        let resp: Value = serde_json::from_slice(&ps.open(&out[0].1[0]).unwrap().unwrap()).unwrap();
        assert_eq!(resp["ok"], true);
        let pid: [u8; 16] = unb64(resp["r"]["paired"]["pid"].as_str().unwrap()).unwrap().try_into().unwrap();
        let psk: [u8; 32] = unb64(resp["r"]["paired"]["psk"].as_str().unwrap()).unwrap().try_into().unwrap();
        assert_eq!(resp["r"]["paired"]["room"], id.room());
        let dev = device(&conn, &hex(&pid)).unwrap();
        assert_eq!(dev.name, "iPhone");
        assert!(!dev.can_reply);
        assert_eq!(dev.acct.as_deref(), Some("0123456789abcdef"));

        // 같은 통로에서 바로 RPC
        let q = ps.seal(br#"{"id":2,"m":"sessions","p":{}}"#).unwrap();
        let a = r.on_data(1, &q[0]).unwrap();
        let resp: Value = serde_json::from_slice(&ps.open(&a[0]).unwrap().unwrap()).unwrap();
        assert_eq!(resp["id"], 2);
        assert_eq!(resp["ok"], true);

        // 한 번 쓴 제안으로 다시 페어링 → 거절
        r.chans.insert(2, Chan::Await { since: Instant::now() });
        let mut ini = TestInitiator::new(&phone.private, &id.public, &s, MODE_PAIR, &[0u8; 16], None);
        assert!(r.on_data(2, &first(MODE_PAIR, &[0u8; 16], &ini.first())).is_err());

        // 연결 모드: 저장된 psk 로
        r.chans.insert(3, Chan::Await { since: Instant::now() });
        let mut ini = TestInitiator::new(&phone.private, &id.public, &psk, MODE_CONNECT, &pid, None);
        let m2 = r.on_data(3, &first(MODE_CONNECT, &pid, &ini.first())).unwrap();
        let mut ps3 = ini.finish(&m2[0]).unwrap();
        // hello(계정 대조) 전에는 아무것도 받지 않는다
        let base = r.phones(); // 페어링한 통로(1번)는 이미 인사를 마쳤다
        let q = ps3.seal(br#"{"id":1,"m":"sessions","p":{}}"#).unwrap();
        let resp: Value = serde_json::from_slice(&ps3.open(&r.on_data(3, &q[0]).unwrap()[0]).unwrap().unwrap()).unwrap();
        assert_eq!(resp["err"], "hello_required");
        assert_eq!(r.phones(), base, "hello 전 통로는 '폰이 보는 중'으로 세지 않는다(푸시를 막지 않게)");
        let q = ps3.seal(br#"{"id":2,"m":"hello","p":{"name":"iPhone","acct":"0123456789abcdef"}}"#).unwrap();
        let resp: Value = serde_json::from_slice(&ps3.open(&r.on_data(3, &q[0]).unwrap()[0]).unwrap().unwrap()).unwrap();
        assert_eq!(resp["r"]["can_reply"], false);
        assert_eq!(r.phones(), base + 1);

        // hello 없이 말만 거는 통로는 30초 뒤 닫는다(폰 자리 점거 방지)
        r.chans.insert(7, Chan::Await { since: Instant::now() });
        let mut ini = TestInitiator::new(&phone.private, &id.public, &psk, MODE_CONNECT, &pid, None);
        let m2 = r.on_data(7, &first(MODE_CONNECT, &pid, &ini.first())).unwrap();
        let mut ps7 = ini.finish(&m2[0]).unwrap();
        let q = ps7.seal(br#"{"id":1,"m":"sessions","p":{}}"#).unwrap();
        r.on_data(7, &q[0]).unwrap();
        assert!(r.pairing_tick().iter().all(|(ch, _, _)| *ch != 7), "30초 전에는 두고");
        if let Some(Chan::Ready { opened, .. }) = r.chans.get_mut(&7) {
            *opened = Instant::now() - Duration::from_secs(31);
        }
        assert!(r.pairing_tick().iter().any(|(ch, _, close)| *ch == 7 && *close));
        assert!(!r.chans.contains_key(&7));
        assert_eq!(r.phones(), base + 1);

        // 최근 60초 전송량이 중계 한도에 가까우면 큰 사진(att_get)은 미룬다 — 한도를 넘으면 중계가 PC 를 끊는다
        for _ in 0..OUT_FRAMES_SOFT {
            r.sent.push_back((Instant::now(), 100));
        }
        let q = ps3.seal(br#"{"id":4,"m":"att_get","p":{"id":"0000000000000000000000000000000000000000000000000000000000000000"}}"#).unwrap();
        let resp: Value = serde_json::from_slice(&ps3.open(&r.on_data(3, &q[0]).unwrap()[0]).unwrap().unwrap()).unwrap();
        assert_eq!(resp["err"], "busy", "{resp}");
        r.sent.clear();
        r.sent.push_back((Instant::now() - Duration::from_secs(61), OUT_BYTES_SOFT));
        assert!(!r.out_busy(), "60초가 지난 전송은 세지 않는다");
        let q = ps3.seal(br#"{"id":3,"m":"sessions","p":{}}"#).unwrap();
        let resp: Value = serde_json::from_slice(&ps3.open(&r.on_data(3, &q[0]).unwrap()[0]).unwrap().unwrap()).unwrap();
        assert_eq!(resp["ok"], true);

        // 같은 폰(같은 pid·psk)이라도 다른 코노티 계정으로는 못 본다 — 계정 없이 와도 마찬가지 · 통로를 닫는다
        for (ch, hello) in [
            (5i64, br#"{"id":1,"m":"hello","p":{"name":"iPhone","acct":"fedcba9876543210"}}"#.to_vec()),
            (6i64, br#"{"id":1,"m":"hello","p":{"name":"iPhone"}}"#.to_vec()),
        ] {
            r.chans.insert(ch, Chan::Await { since: Instant::now() });
            let mut ini = TestInitiator::new(&phone.private, &id.public, &psk, MODE_CONNECT, &pid, None);
            let m2 = r.on_data(ch, &first(MODE_CONNECT, &pid, &ini.first())).unwrap();
            let mut ps5 = ini.finish(&m2[0]).unwrap();
            let q = ps5.seal(&hello).unwrap();
            let resp: Value = serde_json::from_slice(&ps5.open(&r.on_data(ch, &q[0]).unwrap()[0]).unwrap().unwrap()).unwrap();
            assert_eq!(resp["err"], "account", "{resp}");
            assert!(resp.get("owner").is_none(), "묶인 계정을 알려 주지 않는다: {resp}");
            assert!(!r.chans.contains_key(&ch), "통로를 닫는다");
        }
        assert_eq!(device(&conn, &hex(&pid)).unwrap().acct.as_deref(), Some("0123456789abcdef"), "묶인 계정은 바뀌지 않는다");

        // 다른 폰 키로 같은 pid·psk → 거절
        let other = generate_keypair().unwrap();
        r.chans.insert(4, Chan::Await { since: Instant::now() });
        let mut ini = TestInitiator::new(&other.private, &id.public, &psk, MODE_CONNECT, &pid, None);
        assert!(r.on_data(4, &first(MODE_CONNECT, &pid, &ini.first())).is_err());

        // 연결 해제 → 통로 닫힘, 기기 사라짐
        let q = ps3.seal(br#"{"id":9,"m":"unpair","p":{}}"#).unwrap();
        r.on_data(3, &q[0]).unwrap();
        assert!(device(&conn, &hex(&pid)).is_none());
        assert!(!r.chans.contains_key(&3));
    }

    #[test]
    fn phone_leaving_clears_pending_and_await_times_out() {
        let (shared, conn, id) = setup();
        let hooks = Hooks { on_pair_request: Box::new(|_, _| {}), on_local_change: Box::new(|_| {}) };
        let mut r = Runner { shared: &shared, conn: &conn, hooks: &hooks, host: crate::relay::TEST_HOST, env: crate::relay::TEST_ENV.into(), name: "PC", version: "t", id: id.clone(), chans: HashMap::new(), closing: Vec::new(), sent: VecDeque::new(), watch: Watch::default() };
        let uri = super::super::new_offer(&shared, crate::relay::TEST_ENV, &id);
        let s: [u8; 32] = unb64(uri.split("&s=").nth(1).unwrap()).unwrap().try_into().unwrap();
        let phone = generate_keypair().unwrap();
        r.chans.insert(1, Chan::Await { since: Instant::now() });
        let mut ini = TestInitiator::new(&phone.private, &id.public, &s, MODE_PAIR, &[0u8; 16], None);
        let m2 = r.on_data(1, &first(MODE_PAIR, &[0u8; 16], &ini.first())).unwrap();
        let (mut ps, h) = ini.finish_with_hash(&m2[0]).unwrap();
        r.on_data(1, &ps.seal(br#"{"id":1,"m":"hello","p":{"name":"x"}}"#).unwrap()[0]).unwrap();
        // PC 창과 폰이 같은 확인 코드를 본다
        assert_eq!(shared.pending.lock().unwrap().as_ref().unwrap().sas, crypto::sas(&h));
        // 폰이 나감 → 다음 틱에 요청이 치워진다(허용을 눌러도 아무 기기도 안 생긴다)
        r.chans.remove(&1);
        r.pairing_tick();
        assert!(shared.pending.lock().unwrap().is_none());
        assert!(super::super::devices(&conn).is_empty());
        // 핸드셰이크 없이 붙어 있는 통로는 10초 뒤 닫힌다
        r.chans.insert(7, Chan::Await { since: Instant::now() - Duration::from_secs(11) });
        let out = r.pairing_tick();
        assert!(out.iter().any(|(ch, _, close)| *ch == 7 && *close));
    }

    #[test]
    fn denied_pairing_stores_nothing() {
        let (shared, conn, id) = setup();
        let hooks = Hooks { on_pair_request: Box::new(|_, _| {}), on_local_change: Box::new(|_| {}) };
        let mut r = Runner { shared: &shared, conn: &conn, hooks: &hooks, host: crate::relay::TEST_HOST, env: crate::relay::TEST_ENV.into(), name: "PC", version: "t", id: id.clone(), chans: HashMap::new(), closing: Vec::new(), sent: VecDeque::new(), watch: Watch::default() };
        let uri = super::super::new_offer(&shared, crate::relay::TEST_ENV, &id);
        let s: [u8; 32] = unb64(uri.split("&s=").nth(1).unwrap()).unwrap().try_into().unwrap();
        let phone = generate_keypair().unwrap();
        r.chans.insert(1, Chan::Await { since: Instant::now() });
        let mut ini = TestInitiator::new(&phone.private, &id.public, &s, MODE_PAIR, &[0u8; 16], None);
        let m2 = r.on_data(1, &first(MODE_PAIR, &[0u8; 16], &ini.first())).unwrap();
        let mut ps = ini.finish(&m2[0]).unwrap();
        r.on_data(1, &ps.seal(br#"{"id":1,"m":"hello","p":{"name":"x"}}"#).unwrap()[0]).unwrap();
        shared.pending.lock().unwrap().as_mut().unwrap().decision = Some((false, true));
        let out = r.pairing_tick();
        assert!(out[0].2, "거절하면 통로를 닫는다");
        let resp: Value = serde_json::from_slice(&ps.open(&out[0].1[0]).unwrap().unwrap()).unwrap();
        assert_eq!(resp["err"], "denied");
        assert!(super::super::devices(&conn).is_empty());
    }

    #[test]
    fn wrong_pairing_secret_never_reaches_approval() {
        let (shared, conn, id) = setup();
        let asked = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let a2 = asked.clone();
        let hooks = Hooks { on_pair_request: Box::new(move |_, _| a2.store(true, Ordering::SeqCst)), on_local_change: Box::new(|_| {}) };
        let mut r = Runner { shared: &shared, conn: &conn, hooks: &hooks, host: crate::relay::TEST_HOST, env: crate::relay::TEST_ENV.into(), name: "PC", version: "t", id: id.clone(), chans: HashMap::new(), closing: Vec::new(), sent: VecDeque::new(), watch: Watch::default() };
        super::super::new_offer(&shared, crate::relay::TEST_ENV, &id);
        let phone = generate_keypair().unwrap();
        r.chans.insert(1, Chan::Await { since: Instant::now() });
        let mut ini = TestInitiator::new(&phone.private, &id.public, &[1u8; 32], MODE_PAIR, &[0u8; 16], None);
        let m2 = r.on_data(1, &first(MODE_PAIR, &[0u8; 16], &ini.first())).unwrap();
        assert!(ini.finish(&m2[0]).is_err(), "폰이 PC 두 번째 메시지에서 psk 불일치를 안다");
        // 공격자가 그래도 무언가를 보내면 PC 는 복호화에 실패해 통로를 닫는다
        assert!(r.on_data(1, &[0u8; 40]).is_err());
        assert!(!asked.load(Ordering::SeqCst));
        assert!(!shared.offer.lock().unwrap().as_ref().unwrap().used);
    }

    // ── 0.12.0 통합(권한 × 전송) ─────────────────────────────────────────────

    use crate::relay::approve::{test_permit, TestPermits};
    use crate::relay::crypto::{Initiator, Keypair};
    use crate::relay::grants::{self, tests::ACCT, Kind, Level};

    fn no_hooks() -> Hooks {
        Hooks { on_pair_request: Box::new(|_, _| {}), on_local_change: Box::new(|_| {}) }
    }

    fn runner<'a>(shared: &'a Shared, conn: &'a Connection, hooks: &'a Hooks, id: &Identity) -> Runner<'a> {
        Runner { shared, conn, hooks, host: crate::relay::TEST_HOST, env: crate::relay::TEST_ENV.into(), name: "PC", version: "t", id: id.clone(), chans: HashMap::new(), closing: Vec::new(), sent: VecDeque::new(), watch: Watch::default() }
    }

    /// 한 통로로 요청 하나 → 응답(없으면 Null)
    fn call(r: &mut Runner, ch: i64, s: &mut Session, req: Value) -> Value {
        let mut out = Value::Null;
        for f in s.seal(req.to_string().as_bytes()).unwrap() {
            for back in r.on_data(ch, &f).unwrap() {
                if let Some(m) = s.open(&back).unwrap() {
                    out = serde_json::from_slice(&m).unwrap();
                }
            }
        }
        out
    }

    /// 연결 모드(0x02)로 통로를 맺는다
    fn connect(r: &mut Runner, ch: i64, pid: &[u8; 16], psk: &[u8; 32], key: &Keypair) -> Session {
        r.chans.insert(ch, Chan::Await { since: Instant::now() });
        let mut ini = Initiator::new(&key.private, &r.id.public, psk, MODE_CONNECT, pid).unwrap();
        let m2 = r.on_data(ch, &ini.first_frame().unwrap()).unwrap();
        ini.finish(&m2[0]).unwrap()
    }

    /// 기기 행 하나(출처·세 열·종류 확정·기기 관리 권한·cid)와 비밀 — 페어링을 마친 상태
    fn put_dev(conn: &Connection, id: &mut Identity, origin: &str, flags: (i64, i64, i64), confirmed: bool, approve: bool, cid: Option<&str>) -> ([u8; 16], [u8; 32], Keypair) {
        let (pid, psk, key) = (random::<16>(), random::<32>(), generate_keypair().unwrap());
        conn.execute(
            "INSERT INTO relay_device (pid, name, phone_pub, can_reply, can_schedule, can_manage, created_at, acct, origin, kind, kind_confirmed, can_approve, cid, permit_acct)
             VALUES (?1, '시험 기기', ?2, ?3, ?4, ?5, '2026-10-01T00:00:00.000Z', ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                hex(&pid),
                hex(&key.public),
                flags.0,
                flags.1,
                flags.2,
                ACCT,
                origin,
                if confirmed { "phone" } else { "unknown" },
                confirmed as i64,
                approve as i64,
                cid,
                cid.map(|_| ACCT)
            ],
        )
        .unwrap();
        id.psks.insert(hex(&pid), psk);
        (pid, psk, key)
    }

    /// 새 QR 을 만들고 폰 하나가 페어링 hello 까지 — (폰 세션, 곧바로 온 답)
    fn pair_until_pending(r: &mut Runner, shared: &Shared, id: &Identity, ch: i64, hello: &str) -> (Session, Option<Value>) {
        let uri = super::super::new_offer(shared, crate::relay::TEST_ENV, id);
        let s: [u8; 32] = unb64(uri.split("&s=").nth(1).unwrap().split('&').next().unwrap()).unwrap().try_into().unwrap();
        let phone = generate_keypair().unwrap();
        r.chans.insert(ch, Chan::Await { since: Instant::now() });
        let mut ini = TestInitiator::new(&phone.private, &id.public, &s, MODE_PAIR, &[0u8; 16], None);
        let m2 = r.on_data(ch, &first(MODE_PAIR, &[0u8; 16], &ini.first())).unwrap();
        let mut ps = ini.finish(&m2[0]).unwrap();
        let f = ps.seal(hello.as_bytes()).unwrap();
        let out = r.on_data(ch, &f[0]).unwrap();
        let reply = out.first().map(|o| serde_json::from_slice::<Value>(&ps.open(o).unwrap().unwrap()).unwrap());
        (ps, reply)
    }

    /// 0.12.0: 새 기기는 허용 창에서 고른 단계·종류로 들어온다 — 옛 버그(기록 관리 = 답 허용)가 없고, 고르지 않은 결정은 보기만.
    /// 실효 단계·종류 확정은 caps 를 보낸 새 클라이언트에게만 싣는다(옛 폰의 페어링 응답은 0.10.1 모양 — D-4)
    #[test]
    fn pairing_uses_window_level_and_kind() {
        let (shared, conn, id) = setup();
        let hooks = no_hooks();
        let mut r = runner(&shared, &conn, &hooks, &id);
        let cases: Vec<(Option<(Level, Kind)>, (bool, bool, bool), &str, bool)> = vec![
            (Some((Level::Reply, Kind::Phone)), (true, false, false), "reply", true),
            (Some((Level::Manage, Kind::Web)), (true, true, true), "manage", true),
            (None, (false, false, false), "view", false), // 옛 결정 튜플만(단계·종류 없음) — 보기만·미확정
        ];
        for (i, (pick, want, level, confirmed)) in cases.into_iter().enumerate() {
            let ch = 10 + i as i64;
            let (mut ps, early) =
                pair_until_pending(&mut r, &shared, &id, ch, r#"{"id":1,"m":"hello","p":{"name":"\u202e새 폰","app":"conoti/1.7.0+web","acct":"0123456789abcdef","caps":["xid1"]}}"#);
            assert!(early.is_none());
            let sas = shared.pending.lock().unwrap().as_ref().unwrap().sas.clone();
            match pick {
                Some((l, k)) => crate::api::decide_pair_on(&shared, true, l, Some(k), &sas).unwrap(),
                None => shared.pending.lock().unwrap().as_mut().unwrap().decision = Some((true, true)),
            }
            let out = r.pairing_tick();
            let resp: Value = serde_json::from_slice(&ps.open(&out[0].1[0]).unwrap().unwrap()).unwrap();
            assert_eq!((resp["r"]["can_reply"].as_bool(), resp["r"]["can_manage"].as_bool(), resp["r"]["can_schedule"].as_bool()), (Some(want.0), Some(want.1), Some(want.2)), "{resp}");
            assert_eq!((resp["r"]["level"].as_str(), resp["r"]["kind_confirmed"].as_bool()), (Some(level), Some(confirmed)));
            assert_eq!(resp["r"]["caps"], json!(["xid1"]), "직접 연결 꺼짐 — p2p1 없음");
            let pid = hex(&TryInto::<[u8; 16]>::try_into(unb64(resp["r"]["paired"]["pid"].as_str().unwrap()).unwrap()).unwrap());
            let g = grants::load(&conn, &pid).unwrap();
            assert_eq!((g.origin, g.kind_confirmed, g.can_approve, g.name.as_str()), (grants::Origin::Qr, confirmed, false, "새 폰"));
            assert_eq!(g.kind_hint(), Some(Kind::Web), "힌트는 글로만 — 사람이 고른 값이 종류");
            assert_eq!(g.path.as_deref(), Some("relay"), "접속 기록(경로만)");
            // 페어링한 통로에서 바로 — caps 를 기억한다(xid1)
            assert!(matches!(r.chans.get(&ch), Some(Chan::Ready { link: Link { caps: Some(_), .. }, .. })));
        }
        // 옛 폰(caps 없음)의 페어링 응답에는 새 필드가 없다
        let (mut ps, _) = pair_until_pending(&mut r, &shared, &id, 20, r#"{"id":1,"m":"hello","p":{"name":"옛 폰","acct":"0123456789abcdef"}}"#);
        let sas = shared.pending.lock().unwrap().as_ref().unwrap().sas.clone();
        crate::api::decide_pair_on(&shared, true, Level::Reply, Some(Kind::Phone), &sas).unwrap();
        let out = r.pairing_tick();
        let resp: Value = serde_json::from_slice(&ps.open(&out[0].1[0]).unwrap().unwrap()).unwrap();
        let keys: Vec<&str> = resp["r"].as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(keys, ["desktop", "version", "can_reply", "can_manage", "can_schedule", "paired"], "0.10.1 과 같은 필드·순서");
    }

    /// 계정 PC 에서 허가증 검증이 실패한 hello 는 `permit` 으로 거절하고 통로를 남긴다 — 허가증 없이 다시 hello 하면 QR 기기로(설계 R5)
    #[test]
    fn pairing_hello_with_unverifiable_permit_is_refused_then_retried_without() {
        let (shared, conn, id) = setup();
        db::set_meta(&conn, "remote.env_id", "01HZY0000000000000000000AB").unwrap();
        let hooks = no_hooks();
        let mut r = runner(&shared, &conn, &hooks, &id);
        let (mut ps, early) = pair_until_pending(&mut r, &shared, &id, 1, r#"{"id":1,"m":"hello","p":{"name":"새 폰","permit":"cp1.x.y"}}"#);
        assert_eq!(early.unwrap()["err"], "permit");
        assert!(shared.pending.lock().unwrap().is_none(), "허용 창을 띄우지 않는다");
        let again = ps.seal(r#"{"id":2,"m":"hello","p":{"name":"새 폰"}}"#.as_bytes()).unwrap();
        assert!(r.on_data(1, &again[0]).unwrap().is_empty(), "같은 통로로 다시 — 허용 대기");
        let sas = shared.pending.lock().unwrap().as_ref().unwrap().sas.clone();
        assert_eq!(shared.pair_ctx.lock().unwrap().as_ref().map(|c| c.origin.clone()), Some("qr".to_string()));
        crate::api::decide_pair_on(&shared, true, Level::View, Some(Kind::Phone), &sas).unwrap();
        let out = r.pairing_tick();
        let resp: Value = serde_json::from_slice(&ps.open(&out[0].1[0]).unwrap().unwrap()).unwrap();
        assert_eq!(resp["ok"], true);
        // 제안 밖의 시도는 센다(자동 폐기 없음)
        let s_bad = [1u8; 32];
        let phone = generate_keypair().unwrap();
        super::super::new_offer(&shared, crate::relay::TEST_ENV, &id);
        r.chans.insert(5, Chan::Await { since: Instant::now() });
        let mut ini = TestInitiator::new(&phone.private, &id.public, &s_bad, MODE_PAIR, &[0u8; 16], None);
        let m2 = r.on_data(5, &first(MODE_PAIR, &[0u8; 16], &ini.first())).unwrap();
        assert!(ini.finish(&m2[0]).is_err(), "비밀이 다르면 폰 쪽에서도 못 맺는다");
        assert!(r.on_data(5, &[7u8; 64]).is_err(), "맺지 못한 기기의 다음 말");
        assert_eq!(shared.offer.lock().unwrap().as_ref().unwrap().attempts, 1);
        // 시험 검증기로 허가증이 통과하면 계정 기기 — 출처가 허용 창에 보이고 행에 cid·검증된 계정
        db::set_meta(&conn, grants::BOUND_ACCT_META, ACCT).unwrap();
        shared.set_permit_check(Arc::new(TestPermits));
        let hello = json!({"id": 1, "m": "hello", "p": {"name": "계정 폰", "permit": test_permit("CIDN", "manage", false)}}).to_string();
        let (mut ps, early) = pair_until_pending(&mut r, &shared, &id, 6, &hello);
        assert!(early.is_none());
        assert_eq!(shared.pair_ctx.lock().unwrap().as_ref().map(|c| c.origin.clone()), Some("account".to_string()));
        let sas = shared.pending.lock().unwrap().as_ref().unwrap().sas.clone();
        crate::api::decide_pair_on(&shared, true, Level::Manage, Some(Kind::Phone), &sas).unwrap();
        let out = r.pairing_tick();
        let resp: Value = serde_json::from_slice(&ps.open(&out[0].1[0]).unwrap().unwrap()).unwrap();
        let pid = hex(&TryInto::<[u8; 16]>::try_into(unb64(resp["r"]["paired"]["pid"].as_str().unwrap()).unwrap()).unwrap());
        let g = grants::load(&conn, &pid).unwrap();
        assert_eq!((g.origin, g.cid.as_deref(), g.permit_acct.as_deref(), g.last_permit_cap), (grants::Origin::Account, Some("CIDN"), Some(ACCT), Some(Level::Manage)));
        // 계정 기기 접속을 끄면 허가증 페어링도 거절(QR 기기로 다시 고르게)
        db::set_meta(&conn, grants::ACCOUNT_SWITCH, "0").unwrap();
        let (_, early) = pair_until_pending(&mut r, &shared, &id, 7, &hello);
        assert_eq!(early.unwrap()["err"], "permit");
    }

    /// 계정 기기의 중계 접속(§5-3): hello 에 허가증(connect)이 있어야 하고(`PermitCheck` — 지금 기본은 모두 거절),
    /// 통과하면 실효 상한이 허가증 cap 으로 · `permit_refresh` 실패면 그 기기 통로 전부 닫기 · 보류·접속 끔이면 거절(보류는 안 풀림)
    #[test]
    fn account_device_relay_hello_needs_verified_permit() {
        let (shared, conn, mut id) = setup();
        db::set_meta(&conn, grants::BOUND_ACCT_META, ACCT).unwrap();
        let (pid, psk, key) = put_dev(&conn, &mut id, "account", (1, 1, 1), true, false, Some("CIDA"));
        let (qpid, qpsk, qkey) = put_dev(&conn, &mut id, "qr", (1, 0, 0), false, false, None);
        shared.set_identity_for_test(id.clone());
        let hooks = no_hooks();
        let mut r = runner(&shared, &conn, &hooks, &id);
        let hello = |permit: Option<String>, caps: bool| {
            let mut p = json!({"acct": ACCT});
            if let Some(x) = permit {
                p["permit"] = json!(x);
            }
            if caps {
                p["caps"] = json!(["xid1", "relay_text1"]);
            }
            json!({"id": 1, "m": "hello", "p": p})
        };
        // 계정 연결 전(NoAccount) — 허가증이 있어도 거절·닫기
        let mut s = connect(&mut r, 1, &pid, &psk, &key);
        assert_eq!(call(&mut r, 1, &mut s, hello(Some(test_permit("CIDA", "manage", false)), true))["err"], "permit");
        assert!(r.closing.contains(&1) && !r.chans.contains_key(&1));
        shared.set_permit_check(Arc::new(TestPermits));
        // 허가증 없음 · 다른 기기의 허가증 → 거절
        for (ch, p) in [(2i64, None), (3, Some(test_permit("OTHER", "manage", false)))] {
            let mut s = connect(&mut r, ch, &pid, &psk, &key);
            assert_eq!(call(&mut r, ch, &mut s, hello(p, true))["err"], "permit");
        }
        // 통과 — 실효 = min(PC 단계, 허가증 cap) · 새 클라이언트에게 실효 단계·종류 확정
        let mut s = connect(&mut r, 4, &pid, &psk, &key);
        let h = call(&mut r, 4, &mut s, hello(Some(test_permit("CIDA", "reply", true)), true));
        assert_eq!((h["r"]["can_reply"].as_bool(), h["r"]["can_manage"].as_bool(), h["r"]["can_schedule"].as_bool()), (Some(true), Some(false), Some(false)), "{h}");
        assert_eq!((h["r"]["level"].as_str(), h["r"]["kind_confirmed"].as_bool()), (Some("reply"), Some(true)));
        assert_eq!(h["r"]["caps"], json!(["xid1", "relay_text1"]));
        let g = grants::load(&conn, &hex(&pid)).unwrap();
        assert_eq!((g.last_permit_cap, g.last_permit_p2p, g.path.as_deref()), (Some(Level::Reply), Some(true), Some("relay")));
        // 재확인(R3) — 통과하면 상한이 바뀐다 · 실패면 그 기기 통로 전부 닫기
        assert_eq!(call(&mut r, 4, &mut s, json!({"id": 2, "m": "permit_refresh", "p": {"permit": test_permit("CIDA", "manage", false)}}))["ok"], true);
        assert_eq!(grants::load(&conn, &hex(&pid)).unwrap().last_permit_cap, Some(Level::Manage));
        let bad = call(&mut r, 4, &mut s, json!({"id": 3, "m": "permit_refresh", "p": {"permit": "junk"}}));
        assert_eq!(bad["err"], "permit");
        assert!(shared.dropped.lock().unwrap().contains(&hex(&pid)), "중계·직접 통로를 닫게 한다");
        // QR 기기는 허가증 없이 그대로(옛 폰) · permit_refresh 는 해당 없음
        let mut q = connect(&mut r, 5, &qpid, &qpsk, &qkey);
        assert_eq!(call(&mut r, 5, &mut q, hello(None, false))["ok"], true);
        assert_eq!(call(&mut r, 5, &mut q, json!({"id": 2, "m": "permit_refresh", "p": {"permit": "x"}}))["err"], "bad_request");
        // 서버 보류 — 유효한 허가증이어도 거절하고 보류는 그대로(R2: 사람만 푼다)
        grants::hold(&conn, &shared, &hex(&pid), grants::HoldCause::ClientRevoked);
        let mut s = connect(&mut r, 6, &pid, &psk, &key);
        assert_eq!(call(&mut r, 6, &mut s, hello(Some(test_permit("CIDA", "manage", false)), true))["err"], "permit");
        assert!(grants::load(&conn, &hex(&pid)).unwrap().server_hold);
        // 계정 기기 접속을 끔 — 보류를 풀어도 거절
        grants::pc_clear_hold(&conn, &hex(&pid)).unwrap();
        db::set_meta(&conn, grants::ACCOUNT_SWITCH, "0").unwrap();
        let mut s = connect(&mut r, 7, &pid, &psk, &key);
        assert_eq!(call(&mut r, 7, &mut s, hello(Some(test_permit("CIDA", "manage", false)), true))["err"], "permit");
    }

    /// 방법 C(§5-4): 기기 관리 권한 기기가 `offer_bind` → 새 기기가 pid=제안 번호로 페어링 → 허가증(link)이 통과하면 허용 창 없이
    /// **보기만·종류 미확정·approved_by** 로 들어온다. 다른 키는 제안을 못 쓰고(제안도 남는다), 허가증이 없거나 틀리면 거절·제안 소비(1회용)
    #[test]
    fn bound_offer_admits_view_only_account_device() {
        let (shared, conn, mut id) = setup();
        db::set_meta(&conn, grants::BOUND_ACCT_META, ACCT).unwrap();
        db::set_meta(&conn, "remote.env_id", "01HZY0000000000000000000AB").unwrap();
        let (dpid, dpsk, dkey) = put_dev(&conn, &mut id, "qr", (1, 1, 1), true, true, None);
        shared.set_identity_for_test(id.clone());
        let asked = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let a2 = asked.clone();
        let hooks = Hooks { on_pair_request: Box::new(move |_, _| a2.store(true, Ordering::SeqCst)), on_local_change: Box::new(|_| {}) };
        let mut r = runner(&shared, &conn, &hooks, &id);
        let mut ds = connect(&mut r, 1, &dpid, &dpsk, &dkey);
        assert_eq!(call(&mut r, 1, &mut ds, json!({"id": 1, "m": "hello", "p": {"acct": ACCT, "caps": ["xid1"]}}))["ok"], true);
        let newcomer = generate_keypair().unwrap();
        let bind = |r: &mut Runner, ds: &mut Session, n: i64| -> ([u8; 16], [u8; 32]) {
            let ob = call(r, 1, ds, json!({"id": n, "m": "offer_bind", "p": {"cpk": b64(&newcomer.public), "name": "새 노트북", "kind": "desktop", "want_reply": true}}));
            assert_eq!(ob["ok"], true, "{ob}");
            (unb64(ob["r"]["offer_id"].as_str().unwrap()).unwrap().try_into().unwrap(), unb64(ob["r"]["s"].as_str().unwrap()).unwrap().try_into().unwrap())
        };
        let pair = |r: &mut Runner, ch: i64, key: &Keypair, oid: &[u8; 16], s: &[u8; 32]| -> Result<Session, String> {
            r.chans.insert(ch, Chan::Await { since: Instant::now() });
            let mut ini = Initiator::new(&key.private, &r.id.public, s, MODE_PAIR, oid).unwrap();
            let m2 = r.on_data(ch, &ini.first_frame().unwrap())?;
            ini.finish(&m2[0])
        };
        let hello = |permit: Option<String>| {
            let mut p = json!({"name": "새 노트북", "app": "conoti/1.8.0+desktop", "acct": ACCT, "caps": ["xid1"]});
            if let Some(x) = permit {
                p["permit"] = json!(x);
            }
            json!({"id": 1, "m": "hello", "p": p})
        };
        // (가) 다른 키는 제안을 못 쓴다 — 제안은 남는다(엉터리 첫 메시지로 없앨 수 없음)
        let (oid, s) = bind(&mut r, &mut ds, 2);
        let stranger = generate_keypair().unwrap();
        assert!(pair(&mut r, 5, &stranger, &oid, &s).is_err());
        assert_eq!(shared.bound.lock().unwrap().len(), 1);
        // (나) 계정 연결 전(NoAccount) — 허가증 거절·통로 닫기·제안 소비
        let mut cs = pair(&mut r, 6, &newcomer, &oid, &s).unwrap();
        assert_eq!(call(&mut r, 6, &mut cs, hello(Some(test_permit("CIDC", "manage", true))))["err"], "permit");
        assert!(r.closing.contains(&6) && shared.bound.lock().unwrap().is_empty());
        // (다) 허가증 없음 → 거절
        shared.set_permit_check(Arc::new(TestPermits));
        let (oid, s) = bind(&mut r, &mut ds, 3);
        let mut cs = pair(&mut r, 7, &newcomer, &oid, &s).unwrap();
        assert_eq!(call(&mut r, 7, &mut cs, hello(None))["err"], "permit");
        // (라) 통과 — 허용 창 없이 보기만·종류 미확정·승인자 기록·"답하기 요청" 대기
        let (oid, s) = bind(&mut r, &mut ds, 4);
        let mut cs = pair(&mut r, 8, &newcomer, &oid, &s).unwrap();
        let ok = call(&mut r, 8, &mut cs, hello(Some(test_permit("CIDC", "manage", true))));
        assert_eq!(ok["ok"], true, "{ok}");
        assert_eq!((ok["r"]["can_reply"].as_bool(), ok["r"]["level"].as_str(), ok["r"]["kind_confirmed"].as_bool()), (Some(false), Some("view"), Some(false)));
        assert!(!asked.load(Ordering::SeqCst), "허용 창을 띄우지 않는다");
        let npid: [u8; 16] = unb64(ok["r"]["paired"]["pid"].as_str().unwrap()).unwrap().try_into().unwrap();
        let npsk: [u8; 32] = unb64(ok["r"]["paired"]["psk"].as_str().unwrap()).unwrap().try_into().unwrap();
        let g = grants::load(&conn, &hex(&npid)).unwrap();
        assert_eq!((g.origin, g.kind_confirmed, g.approved_by.as_deref(), g.cid.as_deref()), (grants::Origin::Account, false, Some(hex(&dpid).as_str()), Some("CIDC")));
        assert!(g.reply_requested_at.is_some() && g.kind_hint() == Some(Kind::Desktop));
        assert_eq!(Level::floor(g.stored), Level::View);
        // 받은 pid·psk 로 다시 붙기 — 계정 기기라 허가증(connect)으로
        let mut cs = connect(&mut r, 9, &npid, &npsk, &newcomer);
        let again = call(&mut r, 9, &mut cs, json!({"id": 1, "m": "hello", "p": {"acct": ACCT, "permit": test_permit("CIDC", "manage", true)}}));
        assert_eq!((again["ok"].as_bool(), again["r"]["can_reply"].as_bool()), (Some(true), Some(false)));
        // 받은 통로에서 첨부는 중계라 막힌다(계정 기기 — R16)
        let a = call(&mut r, 9, &mut cs, json!({"id": 2, "m": "att_get", "p": {"id": "0".repeat(64), "size": "thumb"}}));
        assert_eq!(a["err"], p2p::RELAY_ATT_BLOCKED);
    }

    #[cfg(feature = "dev-server")]
    /// 이미지 첨부 규격(docs/RELAY.md §4-1)을 dev 중계로: 올리기 → 답에 붙이기 → 받기 → 말풍선 atts.
    ///   cargo test live_dev_relay_images -- --ignored --nocapture
    #[test]
    #[ignore]
    fn live_dev_relay_images() {
        use base64::Engine;
        let b64s = |b: &[u8]| base64::engine::general_purpose::STANDARD.encode(b);
        let dir = std::env::temp_dir().join(format!("aiinbox-relay-img-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        crate::paths::set_data_dir_override(dir.clone());
        let path = dir.join("t.db");
        let c = db::open(&path).unwrap();
        db::migrate(&c).unwrap();
        db::set_meta(&c, "relay.enabled", "1").unwrap();
        db::set_meta(&c, "relay.env", "dev").unwrap();
        // 전달은 하지 않는다 — 확인 대기로 받아 두기만
        db::set_meta(&c, "conoti.confirm", "1").unwrap();
        db::set_meta(&c, "conoti.bg_resume", "1").unwrap();
        c.execute("INSERT INTO session (id, project_dir, first_at, last_at, live_name) VALUES ('sess-img', '/tmp', '2026-09-24T00:00:00Z', '2026-09-24T00:00:00Z', 'img-test')", []).unwrap();
        c.execute("INSERT INTO turn (session_id, prompt_uuid, seq, prompt_at, prompt_text, response_text, status) VALUES ('sess-img', 'u1', 1, '2026-09-24T00:00:00Z', '안녕', '반가워요', 'done')", []).unwrap();
        let kp = generate_keypair().unwrap();
        let id = Identity { key: kp.private, public: kp.public, secret: random(), psks: HashMap::new() };
        let shared = Shared::new();
        shared.set_identity_for_test(id.clone());
        let s2 = shared.clone();
        let hooks = Hooks {
            on_pair_request: Box::new(move |_, _| {
                if let Some(p) = s2.pending.lock().unwrap().as_mut() {
                    p.decision = Some((true, true));
                }
            }),
            on_local_change: Box::new(|_| {}),
        };
        spawn(shared.clone(), path.clone(), hooks, "test".into());
        let t0 = Instant::now();
        while shared.status.lock().unwrap().state != "online" {
            assert!(t0.elapsed() < Duration::from_secs(20));
            std::thread::sleep(Duration::from_millis(100));
        }
        let uri = super::super::new_offer(&shared, "dev", &id);
        let s: [u8; 32] = unb64(uri.split("&s=").nth(1).unwrap()).unwrap().try_into().unwrap();
        let (mut ws, _) = tungstenite::connect("wss://dev.conoti.app/v1/relay/ws").unwrap();
        let sent_bytes = std::cell::Cell::new(0usize);
        let send = |ws: &mut tungstenite::WebSocket<MaybeTlsStream<TcpStream>>, v: Value| {
            let t = v.to_string();
            sent_bytes.set(sent_bytes.get() + t.len());
            ws.send(Message::Text(t)).unwrap()
        };
        let recv = |ws: &mut tungstenite::WebSocket<MaybeTlsStream<TcpStream>>| -> Value {
            loop {
                match ws.read().unwrap() {
                    Message::Text(t) => return serde_json::from_str(&t).unwrap(),
                    Message::Close(f) => panic!("서버가 닫음: {f:?}"),
                    _ => {}
                }
            }
        };
        send(&mut ws, json!({"t": "join", "v": 1, "room": id.room()}));
        assert_eq!(recv(&mut ws)["t"], "ready");
        let phone = generate_keypair().unwrap();
        let mut ini = TestInitiator::new(&phone.private, &id.public, &s, MODE_PAIR, &[0u8; 16], None);
        send(&mut ws, json!({"t": "d", "d": b64(&first(MODE_PAIR, &[0u8; 16], &ini.first()))}));
        let mut ps = ini.finish(&unb64(recv(&mut ws)["d"].as_str().unwrap()).unwrap()).unwrap();
        let mut n = 0;
        let mut call = |ws: &mut tungstenite::WebSocket<MaybeTlsStream<TcpStream>>, ps: &mut Session, m: &str, p: Value| -> Value {
            n += 1;
            for f in ps.seal(json!({"id": n, "m": m, "p": p}).to_string().as_bytes()).unwrap() {
                send(ws, json!({"t": "d", "d": b64(&f)}));
            }
            loop {
                let v = recv(ws);
                if v["t"] != "d" {
                    continue;
                }
                if let Some(m) = ps.open(&unb64(v["d"].as_str().unwrap()).unwrap()).unwrap() {
                    let m: Value = serde_json::from_slice(&m).unwrap();
                    if m.get("ev").is_none() {
                        return m;
                    }
                }
            }
        };
        assert_eq!(call(&mut ws, &mut ps, "hello", json!({"name": "시험 폰"}))["ok"], true);

        // 사진 셋: 작은 PNG 둘 + 1.2MB 남짓한 잡음 JPEG(조각 여럿으로 나뉜다)
        let png = |w: u32, rgb: [u8; 3]| {
            let img = image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(w, w / 2, image::Rgb(rgb)));
            let mut b = std::io::Cursor::new(Vec::new());
            img.write_to(&mut b, image::ImageFormat::Png).unwrap();
            b.into_inner()
        };
        let noise = {
            let mut x: u32 = 12345;
            let img = image::RgbImage::from_fn(1100, 800, |_, _| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                image::Rgb([x as u8, (x >> 8) as u8, (x >> 16) as u8])
            });
            let mut b = Vec::new();
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut b, 75).encode_image(&img).unwrap();
            b
        };
        println!("noise jpeg {} bytes", noise.len());
        assert!(noise.len() < 1_572_864 && noise.len() > 900_000);
        let rid = format!("img-{}-0001", std::process::id());
        let mut ids = vec![];
        for (i, bytes) in [png(64, [200, 0, 0]), png(96, [0, 0, 200]), noise.clone()].iter().enumerate() {
            let t = Instant::now();
            let r = call(&mut ws, &mut ps, "att", json!({"rid": rid, "i": i, "data": b64s(bytes)}));
            println!("att {i} → {} ({} ms)", r, t.elapsed().as_millis());
            assert_eq!(r["ok"], true, "{r}");
            ids.push(r["r"]["id"].as_str().unwrap().to_string());
        }
        // 재전송은 같은 결과
        let again = call(&mut ws, &mut ps, "att", json!({"rid": rid, "i": 0, "data": b64s(&png(64, [200, 0, 0]))}));
        assert_eq!(again["r"]["id"], ids[0].as_str());
        // 한도·형식
        // (1.5MB 넘는 한 장은 단위 시험에서 본다 — 여기서 보내면 폰 전송량 60초 4MiB 를 넘겨 서버가 끊는다: 폰 앱은 스스로 나눠 보낸다)
        assert_eq!(call(&mut ws, &mut ps, "att", json!({"rid": rid, "i": 3, "data": b64s(b"<svg/>")}))["err"], "bad_request");
        // 아직 답에 안 붙은 이미지는 못 받는다
        assert_eq!(call(&mut ws, &mut ps, "att_get", json!({"id": ids[0], "size": "thumb"}))["err"], "not_found");
        // 다른 답 번호로 올린 id 는 못 붙인다
        let r = call(&mut ws, &mut ps, "reply", json!({"sid": "sess-img", "text": "", "rid": "other-rid-0001", "atts": [ids[0]]}));
        assert_eq!(r["err"], "bad_request", "{r}");
        // 이미지만 있는 답
        let r = call(&mut ws, &mut ps, "reply", json!({"sid": "sess-img", "rid": rid, "atts": ids}));
        println!("reply → {}", r["r"]);
        assert_eq!(r["ok"], true, "{r}");
        assert_eq!(r["r"]["state"], "confirm");
        assert_eq!(r["r"]["atts"].as_array().unwrap().len(), 3);
        // 답에 쓴 rid 로는 더 못 올린다
        assert_eq!(call(&mut ws, &mut ps, "att", json!({"rid": rid, "i": 4, "data": b64s(&png(32, [1, 2, 3]))}))["err"], "bad_request");
        // 받기
        for (size, i) in [("thumb", 2), ("view", 2), ("view", 0)] {
            let r = call(&mut ws, &mut ps, "att_get", json!({"id": ids[i], "size": size}));
            assert_eq!(r["ok"], true, "{r}");
            let data = base64::engine::general_purpose::STANDARD.decode(r["r"]["data"].as_str().unwrap()).unwrap();
            println!("att_get {size} #{i} → {} {}x{} {} bytes", r["r"]["mime"], r["r"]["w"], r["r"]["h"], data.len());
            if size == "thumb" {
                assert_eq!(r["r"]["mime"], "image/jpeg");
                assert!(r["r"]["w"].as_i64().unwrap() <= 320);
            }
        }
        // 전달된 요청이라고 치고 — 말풍선에 atts
        let block = crate::attach::block(&c, &ids).unwrap();
        c.execute(
            "INSERT INTO turn (session_id, prompt_uuid, seq, prompt_at, prompt_text, status) VALUES ('sess-img', 'u2', 2, '2026-09-24T01:00:00Z', ?1, 'done')",
            rusqlite::params![format!("{}\n요청: 안녕\n\n\n\n{block}", crate::conoti::REPLY_HEADER)],
        )
        .unwrap();
        let ch = call(&mut ws, &mut ps, "chat", json!({"sid": "sess-img", "limit": 5}));
        let last = ch["r"]["turns"].as_array().unwrap().last().unwrap().clone();
        println!("bubble prompt={:?} atts={}", last["prompt"], last["atts"]);
        assert_eq!(last["atts"].as_array().unwrap().len(), 3);
        assert!(!last["prompt"].as_str().unwrap_or("").contains("attachments"));
        println!("폰이 보낸 프레임 합계 {} bytes", sent_bytes.get());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(feature = "dev-server")]
    /// dev 중계(dev.conoti.app)를 실제로 거치는 왕복: PC 스레드 ↔ 서버 ↔ 시험용 폰.
    ///   cargo test live_dev_relay -- --ignored --nocapture
    #[test]
    #[ignore]
    fn live_dev_relay() {
        let dir = std::env::temp_dir().join(format!("aiinbox-relay-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.db");
        let c = db::open(&path).unwrap();
        db::migrate(&c).unwrap();
        db::set_meta(&c, "relay.enabled", "1").unwrap();
        db::set_meta(&c, "relay.env", "dev").unwrap();
        c.execute("INSERT INTO session (id, project_dir, first_at, last_at, live_name) VALUES ('sess-live', '/tmp', '2026-09-24T00:00:00Z', '2026-09-24T00:00:00Z', 'live-test')", []).unwrap();
        c.execute("INSERT INTO turn (session_id, prompt_uuid, seq, prompt_at, prompt_text, response_text, status) VALUES ('sess-live', 'u1', 1, '2026-09-24T00:00:00Z', '안녕', '반가워요', 'done')", []).unwrap();
        let kp = generate_keypair().unwrap();
        let id = Identity { key: kp.private, public: kp.public, secret: random(), psks: HashMap::new() };
        let shared = Shared::new();
        shared.set_identity_for_test(id.clone());
        let s2 = shared.clone();
        let hooks = Hooks {
            on_pair_request: Box::new(move |_, _| {
                if let Some(p) = s2.pending.lock().unwrap().as_mut() {
                    p.decision = Some((true, true));
                }
            }),
            on_local_change: Box::new(|_| {}),
        };
        spawn(shared.clone(), path.clone(), hooks, "test".into());
        let t0 = Instant::now();
        while shared.status.lock().unwrap().state != "online" {
            assert!(t0.elapsed() < Duration::from_secs(20), "PC 가 중계에 붙지 못함: {:?}", shared.status.lock().unwrap().error);
            std::thread::sleep(Duration::from_millis(100));
        }
        let uri = super::super::new_offer(&shared, "dev", &id);
        let s: [u8; 32] = unb64(uri.split("&s=").nth(1).unwrap()).unwrap().try_into().unwrap();

        // 폰 역할
        let (mut ws, _) = tungstenite::connect("wss://dev.conoti.app/v1/relay/ws").unwrap();
        let send = |ws: &mut tungstenite::WebSocket<MaybeTlsStream<TcpStream>>, v: Value| ws.send(Message::Text(v.to_string())).unwrap();
        let recv = |ws: &mut tungstenite::WebSocket<MaybeTlsStream<TcpStream>>| -> Value {
            loop {
                if let Message::Text(t) = ws.read().unwrap() {
                    return serde_json::from_str(&t).unwrap();
                }
            }
        };
        send(&mut ws, json!({"t": "join", "v": 1, "room": id.room()}));
        assert_eq!(recv(&mut ws)["t"], "ready");
        let phone = generate_keypair().unwrap();
        let mut ini = TestInitiator::new(&phone.private, &id.public, &s, MODE_PAIR, &[0u8; 16], None);
        send(&mut ws, json!({"t": "d", "d": b64(&first(MODE_PAIR, &[0u8; 16], &ini.first()))}));
        let m2 = unb64(recv(&mut ws)["d"].as_str().unwrap()).unwrap();
        let mut ps = ini.finish(&m2).unwrap();
        let rpc_call = |ws: &mut tungstenite::WebSocket<MaybeTlsStream<TcpStream>>, ps: &mut Session, req: Value| -> Value {
            for f in ps.seal(req.to_string().as_bytes()).unwrap() {
                send(ws, json!({"t": "d", "d": b64(&f)}));
            }
            loop {
                let v = recv(ws);
                if v["t"] != "d" {
                    continue;
                }
                if let Some(m) = ps.open(&unb64(v["d"].as_str().unwrap()).unwrap()).unwrap() {
                    let m: Value = serde_json::from_slice(&m).unwrap();
                    if m.get("ev").is_none() {
                        return m;
                    }
                }
            }
        };
        let hello = rpc_call(&mut ws, &mut ps, json!({"id": 1, "m": "hello", "p": {"name": "시험 폰"}}));
        assert_eq!(hello["ok"], true, "{hello}");
        assert!(hello["r"]["paired"]["psk"].is_string());
        let ss = rpc_call(&mut ws, &mut ps, json!({"id": 2, "m": "sessions", "p": {}}));
        assert_eq!(ss["r"]["items"][0]["name"], "live-test");
        let tid = rpc_call(&mut ws, &mut ps, json!({"id": 3, "m": "chat", "p": {"sid": "sess-live"}}))["r"]["turns"][0]["id"].as_i64().unwrap();
        let doc = rpc_call(&mut ws, &mut ps, json!({"id": 4, "m": "turn", "p": {"id": tid}}));
        assert!(doc["r"]["markdown"].as_str().unwrap().contains("반가워요"));
        // 세션 관리(규격 §4-2) — 보관 → 보관함 → 되돌리기 → 지우기
        assert_eq!(hello["r"]["can_manage"], true);
        // 0.10.0: 예약 허용은 기기별로 꺼져 있다(기본) — hello 에 실린 값 · 예약 rpc 는 거절 · 목록·태그 조회는 통한다
        assert_eq!(hello["r"]["can_schedule"], false, "{hello}");
        let sa = rpc_call(&mut ws, &mut ps, json!({"id": 101, "m": "sched_add", "p": {"rid": "rid-e2e-sched-1", "sid": "sess-live", "text": "x", "when": {"after_min": 5}}}));
        assert_eq!((sa["ok"].clone(), sa["err"].clone()), (json!(false), json!("rejected")), "{sa}");
        let sl = rpc_call(&mut ws, &mut ps, json!({"id": 102, "m": "sched_list", "p": {}}));
        assert_eq!((sl["ok"].clone(), sl["r"]["can_schedule"].clone()), (json!(true), json!(false)), "{sl}");
        let tl = rpc_call(&mut ws, &mut ps, json!({"id": 103, "m": "tag_list", "p": {}}));
        assert_eq!(tl["ok"], true, "{tl}");
        let ss0 = rpc_call(&mut ws, &mut ps, json!({"id": 104, "m": "sessions", "p": {}}));
        assert_eq!(ss0["r"]["can_schedule"], false, "{ss0}");
        let sid = json!(["sess-live"]);
        let r = rpc_call(&mut ws, &mut ps, json!({"id": 5, "m": "manage", "p": {"op": "archive", "sids": sid}}));
        assert_eq!(r["r"]["n"], 1, "{r}");
        let ss = rpc_call(&mut ws, &mut ps, json!({"id": 6, "m": "sessions", "p": {}}));
        assert!(ss["r"]["items"].as_array().unwrap().is_empty());
        let ar = rpc_call(&mut ws, &mut ps, json!({"id": 7, "m": "sessions", "p": {"filter": "archived"}}));
        assert_eq!(ar["r"]["items"][0]["archived"], true, "{ar}");
        let r = rpc_call(&mut ws, &mut ps, json!({"id": 8, "m": "manage", "p": {"op": "unarchive", "sids": sid}}));
        assert_eq!(r["r"]["n"], 1);
        let r = rpc_call(&mut ws, &mut ps, json!({"id": 9, "m": "tidy", "p": {"kind": "short"}}));
        assert_eq!(r["ok"], true, "{r}");
        let r = rpc_call(&mut ws, &mut ps, json!({"id": 10, "m": "manage", "p": {"op": "delete", "sids": sid}}));
        assert_eq!(r["r"]["deleted"], json!(["sess-live"]), "{r}");
        let gone = rpc_call(&mut ws, &mut ps, json!({"id": 11, "m": "chat", "p": {"sid": "sess-live"}}));
        assert_eq!(gone["err"], "not_found");
        println!("dev 중계 왕복 OK: {} · 세션 관리 OK", doc["r"]["title"]);
        let _ = ws.close(None);
        db::set_meta(&c, "relay.enabled", "0").unwrap();
        std::thread::sleep(Duration::from_millis(1500));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(feature = "dev-server")]
    /// 시험용 DB 경로 — 실제 데이터 폴더의 DB 는 거부하고, 사진 등 데이터 폴더도 DB 옆으로 돌린다(실제 폴더에 쓰지 않게).
    fn sim_db() -> std::path::PathBuf {
        let path = std::path::PathBuf::from(std::env::var("AI_INBOX_SIM_DB").expect("AI_INBOX_SIM_DB"));
        let real = crate::paths::data_dir();
        let abs = path.canonicalize().unwrap_or_else(|_| path.clone());
        assert!(
            !abs.starts_with(real.canonicalize().unwrap_or(real)),
            "실제 데이터 폴더의 DB 는 쓰지 않는다 — 복사본을 다른 폴더에 두고 넘겨라"
        );
        crate::paths::set_data_dir_override(abs.parent().expect("DB 폴더").to_path_buf());
        path
    }

    #[cfg(feature = "dev-server")]
    /// 시뮬레이터 E2E 용 PC 역할: 실제 DB 의 **복사본**(또는 가짜 기록으로 만든 DB)으로 dev 중계에 붙고, 페어링을 자동 허용한다(시험 코드에만 있음).
    ///   AI_INBOX_SIM_DB=<복사본 경로> AI_INBOX_SIM_OUT=<페어링 주소를 쓸 파일> AI_INBOX_SIM_SECS=900 \
    ///   cargo test serve_dev_for_simulator -- --ignored --nocapture
    #[test]
    #[ignore]
    fn serve_dev_for_simulator() {
        let path = sim_db();
        let out = std::env::var("AI_INBOX_SIM_OUT").expect("AI_INBOX_SIM_OUT");
        let secs: u64 = std::env::var("AI_INBOX_SIM_SECS").ok().and_then(|v| v.parse().ok()).unwrap_or(900);
        let c = db::open(&path).unwrap();
        db::migrate(&c).unwrap();
        db::set_meta(&c, "relay.enabled", "1").unwrap();
        db::set_meta(&c, "relay.env", "dev").unwrap();
        // 폰 입력창까지 시험할 때는 AI_INBOX_SIM_BG_RESUME=1 — 꺼진 세션이 답을 받는 것처럼 보인다(전달 스레드가 없어 실제로 넣지는 않는다)
        let bg = if std::env::var("AI_INBOX_SIM_BG_RESUME").as_deref() == Ok("1") { "1" } else { "0" };
        db::set_meta(&c, "conoti.bg_resume", bg).unwrap();
        let kp = generate_keypair().unwrap();
        let id = Identity { key: kp.private, public: kp.public, secret: random(), psks: HashMap::new() };
        let shared = Shared::new();
        shared.set_identity_for_test(id.clone());
        let s2 = shared.clone();
        let hooks = Hooks {
            on_pair_request: Box::new(move |name, sas| {
                println!("페어링 요청: {name} · 확인 코드 {sas} → 4초 뒤 자동 허용(폰 대기 화면을 찍을 틈)");
                let s3 = s2.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_secs(4));
                    if let Some(p) = s3.pending.lock().unwrap().as_mut() {
                        p.decision = Some((true, true));
                    }
                });
            }),
            on_local_change: Box::new(|s| println!("폰이 바꿈: {s:?}")),
        };
        spawn(shared.clone(), path, hooks, "sim".into());
        let t0 = Instant::now();
        while shared.status.lock().unwrap().state != "online" {
            assert!(t0.elapsed() < Duration::from_secs(20), "중계에 붙지 못함");
            std::thread::sleep(Duration::from_millis(100));
        }
        let uri = super::super::new_offer(&shared, "dev", &id);
        std::fs::write(&out, &uri).unwrap();
        println!("페어링 주소를 {out} 에 씀. {secs}초 동안 대기");
        let mut last = String::new();
        while t0.elapsed() < Duration::from_secs(secs) {
            let st = shared.status.lock().unwrap().clone();
            let line = format!("{} 폰 {}대", st.state, st.phones_online);
            if line != last {
                println!("{line}");
                last = line;
            }
            // 제안이 쓰였거나 만료되면 새로 만든다(여러 번 시험할 수 있게)
            let renew = shared.offer.lock().unwrap().as_ref().map(|o| o.used || Instant::now() > o.expires).unwrap_or(true);
            if renew {
                std::fs::write(&out, super::super::new_offer(&shared, "dev", &id)).unwrap();
            }
            std::thread::sleep(Duration::from_millis(500));
        }
    }

    #[cfg(feature = "dev-server")]
    /// 폰 답 → dev 중계 → PC → 채널 → 실제 Claude 세션까지. 채널과 함께 떠 있는 세션이 있어야 한다.
    ///   AI_INBOX_SIM_DB=<실제 DB 복사본> AI_INBOX_REPLY_SID=<세션 id> cargo test live_reply_to_channel -- --ignored --nocapture
    #[test]
    #[ignore]
    fn live_reply_to_channel() {
        let path = sim_db();
        let sid = std::env::var("AI_INBOX_REPLY_SID").expect("AI_INBOX_REPLY_SID");
        let c = db::open(&path).unwrap();
        db::migrate(&c).unwrap();
        db::set_meta(&c, "relay.enabled", "1").unwrap();
        db::set_meta(&c, "relay.env", "dev").unwrap();
        let kp = generate_keypair().unwrap();
        let id = Identity { key: kp.private, public: kp.public, secret: random(), psks: HashMap::new() };
        let shared = Shared::new();
        shared.set_identity_for_test(id.clone());
        let s2 = shared.clone();
        let hooks = Hooks {
            on_pair_request: Box::new(move |_, _| {
                if let Some(p) = s2.pending.lock().unwrap().as_mut() {
                    p.decision = Some((true, true));
                }
            }),
            on_local_change: Box::new(|_| {}),
        };
        spawn(shared.clone(), path.clone(), hooks, "test".into());
        let p2 = path.clone();
        std::thread::spawn(move || {
            let mut pipe = crate::conoti::Pipeline::new(db::open(&p2).unwrap());
            loop {
                pipe.tick(&crate::deliver::LocalDeliver { bg_resume: false });
                std::thread::sleep(Duration::from_millis(500));
            }
        });
        let t0 = Instant::now();
        while shared.status.lock().unwrap().state != "online" {
            assert!(t0.elapsed() < Duration::from_secs(20));
            std::thread::sleep(Duration::from_millis(100));
        }
        let uri = super::super::new_offer(&shared, "dev", &id);
        let s: [u8; 32] = unb64(uri.split("&s=").nth(1).unwrap()).unwrap().try_into().unwrap();
        let (mut ws, _) = tungstenite::connect("wss://dev.conoti.app/v1/relay/ws").unwrap();
        let send = |ws: &mut tungstenite::WebSocket<MaybeTlsStream<TcpStream>>, v: Value| ws.send(Message::Text(v.to_string())).unwrap();
        let recv = |ws: &mut tungstenite::WebSocket<MaybeTlsStream<TcpStream>>| -> Value {
            loop {
                if let Message::Text(t) = ws.read().unwrap() {
                    return serde_json::from_str(&t).unwrap();
                }
            }
        };
        send(&mut ws, json!({"t": "join", "v": 1, "room": id.room()}));
        assert_eq!(recv(&mut ws)["t"], "ready");
        let phone = generate_keypair().unwrap();
        let mut ini = TestInitiator::new(&phone.private, &id.public, &s, MODE_PAIR, &[0u8; 16], None);
        send(&mut ws, json!({"t": "d", "d": b64(&first(MODE_PAIR, &[0u8; 16], &ini.first()))}));
        let mut ps = ini.finish(&unb64(recv(&mut ws)["d"].as_str().unwrap()).unwrap()).unwrap();
        let mut n = 0;
        let mut call = |ws: &mut tungstenite::WebSocket<MaybeTlsStream<TcpStream>>, ps: &mut Session, m: &str, p: Value| -> Value {
            n += 1;
            for f in ps.seal(json!({"id": n, "m": m, "p": p}).to_string().as_bytes()).unwrap() {
                send(ws, json!({"t": "d", "d": b64(&f)}));
            }
            loop {
                let v = recv(ws);
                if v["t"] != "d" {
                    continue;
                }
                if let Some(m) = ps.open(&unb64(v["d"].as_str().unwrap()).unwrap()).unwrap() {
                    let m: Value = serde_json::from_slice(&m).unwrap();
                    if m.get("ev").is_none() {
                        return m;
                    }
                }
            }
        };
        assert_eq!(call(&mut ws, &mut ps, "hello", json!({"name": "시험 폰"}))["ok"], true);
        let head = call(&mut ws, &mut ps, "chat", json!({"sid": sid, "limit": 3}))["r"]["session"].clone();
        println!("세션 머리: can_reply={} reply_block={:?} channel={}", head["can_reply"], head["reply_block"], head["channel"]);
        assert_eq!(head["can_reply"], true, "채널이 살아 있어야 한다");
        let rid = format!("e2e-{}", std::process::id());
        let r = call(&mut ws, &mut ps, "reply", json!({"sid": sid, "text": "E2E 시험입니다. '폰 답 받았음' 이라고만 답해 주세요.", "rid": rid}));
        println!("reply → {}", r["r"]);
        let t1 = Instant::now();
        loop {
            let ch = call(&mut ws, &mut ps, "chat", json!({"sid": sid, "limit": 1}));
            let st = ch["r"]["replies"].as_array().and_then(|a| a.iter().find(|x| x["rid"] == rid.as_str())).map(|x| (x["state"].clone(), x["note"].clone()));
            if let Some((state, note)) = &st {
                if state != "delivering" {
                    println!("상태: {state} ({note})");
                    assert_eq!(state, "delivered");
                    break;
                }
            }
            assert!(t1.elapsed() < Duration::from_secs(30), "전달되지 않음: {st:?}");
            std::thread::sleep(Duration::from_millis(700));
        }
        let _ = ws.close(None);
        db::set_meta(&c, "relay.enabled", "0").unwrap();
        std::thread::sleep(Duration::from_millis(1500));
    }
}

// 전송 계층 시험 — 사건 루프 골든 바이트·텍스트 전용·caps·xid·꺼짐(기능 p2p 켬·끔 모두)
#[cfg(test)]
#[path = "net_tests.rs"]
mod net_tests;
// 세션 스킬의 화면 옮기기(`{"ev":"focus"}`) — 그 기기의 focus1 통로에만
#[cfg(test)]
#[path = "focus_tests.rs"]
mod focus_tests;
// 계정 연결 끝에서 끝 — 가짜 코노티 서버(HTTP, 127.0.0.1)·실제 Ed25519 허가증·회전·악의적 서버
#[cfg(test)]
#[path = "account_tests.rs"]
mod account_tests;
// 직접 연결 끝에서 끝 — 같은 프로세스 안 두 peer(실제 WebRTC, 루프백)
#[cfg(all(test, feature = "p2p"))]
#[path = "p2p_e2e.rs"]
mod p2p_e2e;

// 운영 코노티 호환 시험(docs/COMPAT.md) — 구 폰 시뮬레이터와 0.8.0 기준선 대조
#[cfg(test)]
#[path = "compat_driver.rs"]
mod compat_driver;
#[cfg(test)]
#[path = "compat_tests.rs"]
mod compat_tests;
// 보안 리뷰 지적의 회귀 시험(탐침 A~E · via=env · env 묶음 · 송신 대기열)
#[cfg(test)]
#[path = "device_guard_tests.rs"]
mod device_guard_tests;
// 보안 리뷰 수정 × 허가증·계정 연결 상호작용 — 실제 Ed25519 허가증·가짜 코노티 서버로
#[cfg(test)]
#[path = "permit_link_tests.rs"]
mod permit_link_tests;
// 허가증·계정 연결 보안 리뷰 지적의 회귀 시험(계정 바꿔치기·잠자기·payload 상한·xid digest·시계 점프·잠금·퍼저·M6/M11)
#[cfg(test)]
#[path = "link_guard_tests.rs"]
mod link_guard_tests;
// 계정 파일 리뷰 지적의 회귀 시험(읽기 오류 ≠ 손상·디스크에만 있는 계정 끊기·지난 오류·jti 잊기 경계·test kid·잠금 오류 구분·계정 일치)
#[cfg(test)]
#[path = "account_file_tests.rs"]
mod account_file_tests;
// 예약 폰 규격 — 예약 항목 `by` · 예약 거절 프레임 최상위 `reason_code` 가 더하기만인지(진짜 요청 경로로)
#[cfg(test)]
#[path = "sched_compat_tests.rs"]
mod sched_compat_tests;
// PC → 서버 권한 미러(스냅숏·지운 기기 revoked 한 번·디바운스·401 한 번 다시·백오프·무전송 조건·404 점검)와 다시 붙기 흔들기
#[cfg(test)]
#[path = "mirror_tests.rs"]
mod mirror_tests;
// 몰린 재연결 흩기: 서버 원인 첫 다시 붙기 1~10초 · env_err=auth 첫 다시 묶기 0~5초 · 자동 다시 붙기로 묶인 직후 첫 미러 +0~10초(난수원 주입)
#[cfg(test)]
#[path = "reconnect_jitter_tests.rs"]
mod reconnect_jitter_tests;
// 첫 다시 붙기 흩기는 서버 원인일 때만(잠자기 복귀·망 바뀜·보내기 실패는 곧바로) · 서버 신호 env_reactivated 의 다시 붙기 0~5초 흩기
#[cfg(test)]
#[path = "reconnect_cause_tests.rs"]
mod reconnect_cause_tests;
// 모델 호출 하루 상한은 PC 설정 화면에서만: 폰 rpc(실제 요청 경로)로 바꿀 수 없고, relay/ 실행 코드가 상한을 쓰지 않는다(소스 울타리)
#[cfg(test)]
#[path = "daily_cap_tests.rs"]
mod daily_cap_tests;
// 0.13.0 폰의 세션 목록·정리·되돌리기(RELAY §4-6) — 실제 요청 경로로: sess1 되돌려 알리기·없으면 unknown_method·허용 단계·왕복·재전송·한도
#[cfg(test)]
#[path = "sess_tests.rs"]
mod sess_tests;
// 0.13.0 폰의 음성 대화 받아쓰기(RELAY §4-7) — 실제 요청 경로로: voice1 되돌려 알리기(설정·답 허용)·없으면 unknown_method·허용 단계·왕복·이어받기·중복·한도
#[cfg(test)]
#[path = "voice_tests.rs"]
mod voice_tests;
// 0.13.0 폰의 구독 사용량 보기(RELAY §4-8) — 실제 요청 경로로: usage1 되돌려 알리기(설정)·없으면 unknown_method·꺼짐 거절·응답 모양
#[cfg(test)]
#[path = "usage_get_tests.rs"]
mod usage_get_tests;

// 0.13.0 폰의 이미지 위임 허용·거부(RELAY §4-9) — 실제 요청 경로로: imgreq1 되돌려 알리기(기기 관리 권한·설정)·없으면 unknown_method·
// 같은 상태 기계(먼저 답한 쪽)·재전송·자격 재확인·계정 기기 텍스트 전용·MCP 도구 → 폰 허용 → 가짜 codex 왕복
#[cfg(test)]
#[path = "img_phone_tests.rs"]
mod img_phone_tests;

// 0.13.0 폰의 작업 위임 허용·거부(RELAY §4-10) — 실제 요청 경로로: dlgreq1 되돌려 알리기·없으면 unknown_method·같은 상태 기계·재전송·쓰기는 거부만
#[cfg(test)]
#[path = "dlg_phone_tests.rs"]
mod dlg_phone_tests;

// 0.14.0 폰의 허용 확인·질문 답(RELAY §4-11) — 실제 요청 경로로: perm1 되돌려 알리기(설정 기본 꺼짐·기기 관리 권한)·없으면 unknown_method·
// PC 화면과 같은 상태 기계(먼저 답한 쪽)·재전송·응답 파일 규격
#[cfg(test)]
#[path = "perm_phone_tests.rs"]
mod perm_phone_tests;

// 0.14.0 폰의 세션 명령(RELAY §4-12) — 실제 요청 경로로: cmd1 되돌려 알리기(설정 기본 켬·기기 관리 권한)·없으면 unknown_method·
// 목록 → 실행 · 재전송(같은 x)은 한 번만 돈다
#[cfg(test)]
#[path = "cmd_phone_tests.rs"]
mod cmd_phone_tests;

// 0.14.0 폰의 세션 설정(RELAY §4-13) — 실제 요청 경로로: ctl1 되돌려 알리기(설정 기본 켬·기기 관리 권한)·없으면 unknown_method·
// 바꾸기 재전송(같은 x)은 한 번만 적용 · 폰 caps 개수가 옛 PC 상한 안
#[cfg(test)]
#[path = "ctl_phone_tests.rs"]
mod ctl_phone_tests;
