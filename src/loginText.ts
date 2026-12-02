/**
 * 코노티 계정 로그인(설정 → 계정 → 코노티 로그인) 화면의 **문구 한 곳**(앱과 같은 합니다체).
 *
 * - 오류 코드·로그아웃 이유·저장 위치의 열쇠는 Rust(`src-tauri/src/account_login/mod.rs` 의 `ERROR_CODES`·`OUT_REASONS`,
 *   `store.rs` 의 `StoreKind`)와 같다 — 양쪽 시험이 대조한다(Rust `error_codes_and_reasons_are_known_to_the_screen` · `tests/loginText.test.ts`).
 * - 로그인(공지·알림 등 코노티 기능)과 PC 연결(설정 → 계정 → 코노티 계정, AI 작업 원격)을 섞어 쓰지 않는다 — 두 카드는 같은 범주에 나란히 있다.
 * - 서버가 보낸 글은 끼우지 않는다 — 계정 표시(이름·가린 이메일)와 요금제 이름표만.
 */
import type { EmbedEndReason, EmbedState, LoginOutReason, LoginState, LoginStoreKind } from "./api";

export const LOGIN = {
  title: "코노티 로그인",
  intro:
    "코노티 계정으로 로그인하면 공지방·공지·알림 같은 코노티 기능을 이 컴퓨터의 코노티 창에서 쓸 수 있습니다(코노티 서비스에서 데스크톱 로그인이 열린 뒤부터 — 아직 열리지 않았으면 눌러도 안내만 보입니다). 로그인은 선택입니다 — 하지 않아도 AI 작업 모으기·폰 연결·원격은 지금처럼 동작합니다.",
  vsLink: "로그인 = 공지·알림 등 코노티 기능 · PC 연결(아래 코노티 계정 — PC 연결) = AI 작업 원격. 둘은 따로 켜고 끕니다.",
  googleOnly:
    "가입한 방식(구글)으로만 같은 계정으로 들어갑니다 — 폰에서 다른 방식(애플·카카오·페이스북)으로 가입했다면 별개 계정이 만들어질 수 있습니다(구독·방이 이어지지 않습니다). 새 계정이 만들어질 상황이면 브라우저에서 한 번 더 묻습니다.",
  start: "구글 계정으로 로그인",
  retry: "다시 로그인",
  tryAgain: "다시 시도",
  signingTitle: "브라우저에서 로그인을 마치세요",
  signingBody:
    "열린 브라우저 창에서 구글로 로그인하고 '이 컴퓨터에서 Conoti AI 를 열었나요?'에 확인을 누르세요. 끝나면 이 화면이 저절로 바뀝니다. 내가 시작한 로그인이 아니라면 취소하세요.",
  signingLeft: (left: string) => `남은 시간 ${left}`,
  restoring: "저장된 로그인을 확인하는 중입니다…",
  cancel: "취소",
  rowAccount: "계정",
  rowPlan: "요금제",
  rowStore: "로그인 정보",
  rowSession: "세션",
  sessionLine: (when: string) => `${when}까지 — 자동으로 갱신합니다`,
  sessionOffline: "서버에 닿지 않아 갱신을 미루고 있습니다. 로그인은 그대로입니다.",
  signedIn: "로그인됨",
  refreshNow: "지금 갱신",
  logout: "로그아웃",
  logoutTitle: "코노티에서 로그아웃할까요?",
  logoutBody: "이 컴퓨터의 로그인 정보를 지우고 서버에도 알립니다. PC 연결(AI 작업 원격)과 폰 연결은 그대로입니다.",
  // 서버에 데스크톱 로그인이 없을 때(기능 확인 404 — Rust `LoginState::Unavailable`). 앱에는 들어 있고 서비스 쪽이 열리면 같은 단추로 된다
  unavailableTitle: "코노티 서비스의 데스크톱 로그인이 아직 열리지 않았습니다",
  unavailableBody:
    "이 판에는 로그인 기능이 들어 있지만 코노티 서비스 쪽이 아직 열리지 않아 지금은 로그인할 수 없습니다. 열리면 이 화면에서 로그인할 수 있고, 업데이트 안내로도 알려 드립니다. AI 작업 모으기·폰 연결·원격 등 다른 기능은 그대로 쓰면 됩니다.",
  memoryWarn:
    "로그인 정보를 저장하지 못해 이번 실행 동안만 로그인을 유지합니다. 다음 갱신 때 다시 저장해 보고, 그 전에 앱을 끄면 다시 로그인해야 합니다.",
  stuckWarn:
    "서버가 로그인 갱신을 계속 받아 주지 않습니다(네트워크 장비·방화벽이 막는 경우 등). 로그인은 그대로 두고 다시 시도합니다 — 이어지면 로그아웃한 뒤 다시 로그인하세요.",
  linkMismatch:
    "이 로그인 계정이 PC 연결(AI 작업 원격)에 쓴 코노티 계정과 다릅니다. 같은 계정으로 쓰려면 둘 중 하나를 그 계정으로 다시 연결하세요.",
  fileNote: "보안 저장소를 쓸 수 없어 데이터 폴더 파일(본인만 읽기)에 저장했습니다.",
  planNote: "구독·잉크 구매는 폰의 코노티 앱에서 합니다.",
};

/** refresh 저장 위치 이름표(Rust `StoreKind`) */
export const LOGIN_STORE: Record<LoginStoreKind, string> = {
  macos_keychain: "macOS 키체인에 저장",
  windows_credential: "Windows 자격 증명 관리자에 저장",
  file: "데이터 폴더 파일에 저장(본인만 읽기)",
  memory: "저장 안 됨(이번 실행 동안만)",
};

/** 로그아웃 상태의 이유(Rust `OUT_REASONS`) */
export const LOGIN_OUT: Record<LoginOutReason, string> = {
  logged_out: "로그아웃했습니다.",
  logged_out_local: "이 컴퓨터에서 로그아웃했습니다. 서버에는 알리지 못했지만 이 컴퓨터의 로그인 정보는 지웠습니다.",
  revoked: "다른 곳에서 로그아웃되었습니다. 다시 로그인하세요.",
  reused: "보안을 위해 로그아웃되었습니다. 다시 로그인하세요.",
  expired: "로그인이 만료되었습니다. 다시 로그인하세요.",
};

/** 오류 코드(Rust `ERROR_CODES`) → 문구 */
export const LOGIN_ERR: Record<string, string> = {
  NET: "코노티 서버에 연결하지 못했습니다. 인터넷 연결을 확인하고 다시 시도하세요.",
  SERVER: "코노티 서버에 문제가 있습니다. 잠시 뒤 다시 시도하세요.",
  BAD_RESPONSE: "서버 응답을 읽지 못했습니다. 잠시 뒤 다시 시도하세요.",
  HTTP: "로그인하지 못했습니다. 잠시 뒤 다시 시도하세요.",
  TIMEOUT: "로그인을 기다리다 시간이 지났습니다. 다시 시작하세요.",
  LOOPBACK: "로그인을 받을 준비를 하지 못했습니다(이 컴퓨터의 네트워크 설정). 다시 시도하세요.",
  BROWSER: "브라우저를 열지 못했습니다. 기본 브라우저 설정을 확인하세요.",
  BUSY: "로그인을 시작하지 못했습니다. 다시 시도하세요.",
  DESKTOP_CODE_INVALID: "로그인 코드가 맞지 않거나 만료되었습니다. 다시 시작하세요.",
  ACCOUNT_INACTIVE: "이 계정은 지금 쓸 수 없습니다(탈퇴·정지). 코노티 앱에서 확인하세요.",
  RATE_LIMITED: "로그인 시도가 너무 잦습니다. 1분쯤 뒤 다시 시도하세요.",
  STORE_READ: "저장된 로그인 정보를 읽지 못했습니다(키체인 허용 거절 등). 다시 로그인하세요.",
  STORE_DELETE:
    "로그아웃했지만 이 컴퓨터의 로그인 정보를 지우지 못했습니다. [다시 시도]를 누르세요 — 그 사이 앱을 다시 켜도 로그인되지 않고, 켤 때 다시 지웁니다.",
};

export function loginErrorText(code: string): string {
  return LOGIN_ERR[code] ?? LOGIN_ERR.HTTP;
}

// ── 코노티 창(웹뷰 셸 — Rust `embed`) ───────────────────────────────────────
// 설정의 [코노티 열기]와 메인 화면의 작은 진입점이 같은 문구를 쓴다. 오류 코드·끝 화면 이유의 열쇠는 Rust `embed::ERROR_CODES`·`END_REASONS`.

export const EMBED = {
  open: "코노티 열기",
  openTitle: "코노티 열기 — 공지방·공지·예약·알림 등 코노티 웹 앱을 로그인한 채로 별도 창에서 엽니다",
  close: "창 닫기",
  intro: "코노티 웹 앱(공지방·공지·예약·알림 등 폰 앱의 기능)을 이 컴퓨터의 별도 창에서 로그인한 채로 엽니다.",
  opening: "여는 중…",
  openNote: "코노티 창이 열려 있습니다.",
  needLogin: "코노티 로그인을 하면 이 컴퓨터에서 코노티 창을 열 수 있습니다(설정 → 계정 → 코노티 로그인 · 코노티 서비스에서 데스크톱 로그인이 열린 뒤부터).",
  notReady: "코노티 서비스의 데스크톱 로그인이 아직 열리지 않아 코노티 창도 열 수 없습니다. 데스크톱 로그인이 열리면 로그인한 뒤 쓸 수 있습니다.",
  waitLogin: "로그인을 마치면 코노티 창을 열 수 있습니다.",
  boundary: "코노티 창은 이 앱의 다른 기능에 접근하지 못하고, 코노티 웹 밖의 링크는 기본 브라우저로 엽니다.",
  // Rust `embed::available()` 가 거짓(지금은 macOS 밖 — 상태 `unavailable`)일 때. Rust 시험이 이 줄의 문구를 대조한다
  platformSoon: "코노티 창은 지금 macOS 에서만 열 수 있습니다. Windows 에서는 곧 지원됩니다.",
};

/** 끝 화면의 이유(Rust `embed::END_REASONS`) */
export const EMBED_END: Record<EmbedEndReason, string> = {
  logout: "코노티 창에서 로그아웃했습니다. 이 컴퓨터의 코노티 로그인은 그대로입니다 — [코노티 열기]로 다시 열 수 있습니다.",
  ended: "코노티 창의 로그인이 끝났습니다. [코노티 열기]로 다시 여세요.",
};

/** 오류 코드(Rust `embed::ERROR_CODES`) → 문구 */
export const EMBED_ERR: Record<string, string> = {
  SIGNED_OUT: "코노티 로그인이 끝나 창을 열지 못했습니다. 다시 로그인하세요.",
  NET: "코노티 서버에 연결하지 못했습니다. 인터넷 연결을 확인하고 다시 시도하세요.",
  UNAVAILABLE: "코노티 서비스에서 이 기능이 아직 열리지 않았습니다. 다른 기능은 그대로 쓰면 됩니다.",
  RATE_LIMITED: "너무 자주 열었습니다. 1분쯤 뒤 다시 시도하세요.",
  SERVER: "코노티 서버에 문제가 있습니다. 잠시 뒤 다시 시도하세요.",
  HTTP: "코노티 창을 열지 못했습니다. 잠시 뒤 다시 시도하세요.",
  WINDOW: "코노티 창을 만들지 못했습니다. 앱을 다시 켠 뒤 시도하세요.",
};

export function embedErrorText(code: string): string {
  return EMBED_ERR[code] ?? EMBED_ERR.HTTP;
}

/**
 * 로그인 상태(와 코노티 창 상태) → [코노티 열기]를 켤지와, 꺼졌을 때 보일 안내 한 줄(설정·메인 진입점 공통 — 로그인한 상태에서만 켠다).
 * 이 플랫폼에서 코노티 창을 쓸 수 없으면(`unavailable`) 로그인과 상관없이 꺼지고 그 안내가 먼저다.
 */
export function embedGate(login: LoginState | null, embed?: EmbedState | null): { enabled: boolean; note: string | null } {
  if (embed?.state === "unavailable") return { enabled: false, note: EMBED.platformSoon };
  if (!login) return { enabled: false, note: null };
  switch (login.state) {
    case "signed_in":
      return { enabled: true, note: null };
    case "unavailable":
      return { enabled: false, note: EMBED.notReady };
    case "signing_in":
      return { enabled: false, note: EMBED.waitLogin };
    default:
      return { enabled: false, note: EMBED.needLogin };
  }
}

/** 코노티 창 상태 한 줄(닫힘·여는 중이면 없음) */
export function embedStatusText(s: EmbedState | null): string | null {
  if (!s) return null;
  switch (s.state) {
    case "unavailable":
      return EMBED.platformSoon;
    case "open":
      return EMBED.openNote;
    case "ended":
      return EMBED_END[s.reason] ?? EMBED_END.ended;
    case "error":
      return embedErrorText(s.code);
    default:
      return null;
  }
}

/** 요금제 이름표(서버 plan 값 — 모르는 값은 그대로) */
const PLAN_LABEL: Record<string, string> = { free: "Free", basic: "Basic", ai_pro: "AI Pro", pro: "Pro", professional: "Pro" };

export function planLabel(plan: string | null): string {
  if (!plan) return "—";
  return PLAN_LABEL[plan] ?? plan;
}
