/**
 * 원격(코노티 계정 연결 · 기기 목록의 경로 · 새 기기 승인 · 보안 알림) 화면의 **새 문구 한 곳**(앱과 같은 합니다체).
 *
 * - 상태 한 줄·요금제/보안 알림·등록 오류처럼 Rust 가 정하는 문구는 `src-tauri/src/relay/remote_text.rs` 에 있고, 화면은 받은 그대로 그린다.
 * - 서버가 보낸 글(오류 세부·환경 이름 목록 등)은 여기서 끼우지 않는다 — 숫자(한도·개수)만 쓴다.
 * - 기기 이름은 Rust 가 표준화한 값만 받는다(이름 옆에는 늘 종류 아이콘·출처를 같이 그린다).
 */
import type { DeviceKind } from "./api";

/** 초 → "4:05" */
export function mmss(sec: number): string {
  const s = Math.max(0, Math.floor(sec));
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
}

/** 남은 시간을 대략 — "약 5시간 20분" · "약 40분" · "1분 안" */
export function roughLeft(ms: number): string {
  const m = Math.floor(ms / 60000);
  if (m < 1) return "1분 안";
  if (m < 60) return `약 ${m}분`;
  const h = Math.floor(m / 60);
  const r = m % 60;
  return r ? `약 ${h}시간 ${r}분` : `약 ${h}시간`;
}

/** 이 PC 현지 시각 "10월 3일 14:05" */
export function localWhen(iso: string): string {
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return "";
  return `${d.getMonth() + 1}월 ${d.getDate()}일 ${String(d.getHours()).padStart(2, "0")}:${String(d.getMinutes()).padStart(2, "0")}`;
}

export const ACCOUNT = {
  // 코노티 로그인(설정 → 계정 → 코노티 로그인, 0.13.0 — 공지·알림 등)과 헷갈리지 않게 "PC 연결"을 붙인다
  title: "코노티 계정 — PC 연결",
  intro:
    "이 컴퓨터를 코노티 계정에 연결하면 같은 계정의 폰·브라우저가 컴퓨터 목록에서 이 PC 를 고르고 연결을 청할 수 있습니다. 누구를 들일지와 권한은 늘 이 PC 에서 정합니다. 계정 없이 QR 로만 쓰는 것도 그대로 됩니다. 연결하면 계정으로 들어온 기기마다 이 PC 에서 정한 단계(보기만·답 보내기·예약까지·기록 관리까지)·기기 종류·기기 관리 권한 여부·보류 여부·접속 경로 종류(서버 경유·직접 연결·같은 네트워크·연결 안 됨)·기기를 가리키는 임의 번호를 코노티 서버에 알립니다. 앱·웹에 보여 주는 데만 쓰고, 기기 이름·대화·첨부는 보내지 않습니다.",
  ways: "구글 계정이면 브라우저로 연결합니다. 그 밖의 계정은 코노티 앱의 컴퓨터 목록에서 '이 컴퓨터 추가'로 보낸 요청을 이 PC 에서 허용하면 됩니다.",
  start: "브라우저로 계정 연결",
  restart: "다시 연결",
  relayOff: "폰 연결이 꺼져 있어 계정 기기도 접속할 수 없습니다 — 위의 '폰 연결 켜기'를 켜세요.",
  linkingTitle: "브라우저에서 연결을 마치세요",
  linkingBody: "열린 브라우저 창에서 코노티에 로그인하고 이 PC 를 계정에 추가하세요. 끝나면 이 화면이 저절로 바뀝니다. 창이 안 보이면 브라우저를 확인하세요.",
  linkingLeft: (left: string) => `남은 시간 ${left}`,
  linkingStarted: "브라우저를 열었습니다 — 거기서 연결을 마치세요",
  cancel: "취소",
  rowState: "상태",
  rowName: "이 컴퓨터",
  rowCount: "컴퓨터 수",
  countLine: (active: number, limit: number) => `이 계정의 컴퓨터 ${active}/${limit}`,
  nameNote: "계정 목록에 보이는 이름은 코노티 앱·웹의 컴퓨터 목록에서 바꿉니다(이 PC 는 계정 로그인 없이 연결돼 있어 여기서 바꾸지 않습니다).",
  rename: "앱·웹에서 이름 바꾸기",
  openList: "앱·웹에서 컴퓨터 목록 열기",
  openedBrowser: "브라우저에서 컴퓨터 목록을 열었습니다",
  clockWarn: "이 PC 시계가 서버와 한 시간 넘게 다릅니다 — 계정 기기 접속은 계속 되지만 시계를 맞춰 두세요.",
  keysMissing: "이 버전에는 이 서버의 허가증 확인 열쇠가 없어 계정 기기는 접속할 수 없습니다(QR 기기는 그대로).",
  /** 이 빌드가 지금 서버에 계정 연결을 못 할 때(`can_link` 거짓 — 운영 서버 준비 전) 막힌 단추 옆 안내. Rust `remote_text::LINK_SOON` 과 글자까지 같다 */
  soon: "계정으로 연결은 곧 지원됩니다. 지금은 QR 로 폰과 연결할 수 있습니다.",
  unlink: "연결 끊기",
  otherServer: "이 서버의 계정으로 연결하려면 먼저 [연결 끊기]를 하세요 — 계정은 연결을 끊은 뒤에만 바꿀 수 있습니다.",
  /** 다른 서버의 연결 정보가 남았는데 이 서버엔 아직 계정 연결이 없을 때 — 남은 정보는 쓰지 않는다 */
  otherServerKept: "남아 있는 계정 연결 정보는 이 PC 에서 쓰지 않습니다 — 필요 없으면 [연결 끊기]로 지우세요.",
  unlinkTitle: "코노티 계정 연결을 끊을까요?",
  unlinkBody:
    "끊으면 계정으로 들어온 기기(계정 기기)는 이 PC 에 접속할 수 없고, 목록에 멈춘 채 남습니다. QR 로 연결한 기기는 그대로 씁니다. 다시 연결하면 같은 자리를 씁니다.",
  reinstall: "다시 설치했나요? 예전 자리 이어받기",
  errCode: (code: string) => `오류 코드 ${code}`,
  dismiss: "닫기",
  // 정지 · 유예
  suspendedTitle: "이 컴퓨터는 요금제 한도로 정지됐습니다",
  suspendedBody: "계정 기기는 접속할 수 없지만 목록에서 지워지지는 않습니다. 폰 연결(QR)은 계속 쓸 수 있습니다. 남길 컴퓨터를 바꾸거나 Pro 를 다시 구독하면 다시 켜집니다.",
  keep: "이 컴퓨터를 남기기",
  choose: "다른 컴퓨터 고르기",
  graceTitle: "Pro 가 끝나 남길 컴퓨터를 고르는 중입니다",
  graceBody: (when: string, left: string) =>
    `${when}까지(${left} 남음) 남길 컴퓨터를 고르세요. 고르지 않으면 최근에 쓴 컴퓨터를 남기고 나머지는 정지합니다(지우지 않음).`,
  graceBodyNoTime: "곧 남길 컴퓨터를 고르세요. 고르지 않으면 최근에 쓴 컴퓨터를 남기고 나머지는 정지합니다(지우지 않음).",
  graceLeft: (left: string) => `남은 시간 ${left}`,
} as const;

/**
 * 계정 연결 오류 코드(`last_error.code`, 대문자로 맞춰 찾는다) 중 이 화면이 한 줄 더 안내하는 것 — 오류 문장 자체는 Rust(`remote_text.rs` `enroll_error`).
 * - `ALREADY_LINKED`: 이미 계정에 연결된 PC 에 브라우저 연결·폰 경유 등록이 왔다(계정 전환은 [연결 끊기] 뒤에만)
 * - `LOCKED`: 다른 Conoti AI 가 계정 연결 정보 파일을 잡고 있어 기다리지 못했다
 * - `STEPUP_FAILED`(403): 브라우저의 동작 확인(패스키·복구 코드)이 실패했다
 * - `PERMIT_UNAVAILABLE`(503): 서버가 지금 허가증을 발급하지 못한다(서버 쪽 일시 문제)
 */
export const ACCOUNT_ERR_HINT: Record<string, string> = {
  ALREADY_LINKED:
    "다른 계정으로 바꾸는 것은 [연결 끊기] 뒤에만 됩니다(등록 요청 하나로 계정이 바뀌지 않게 막아 두었습니다). 끊어도 QR 로 연결한 기기는 그대로입니다.",
  LOCKED: "Conoti AI 가 두 개 켜져 있다면 하나를 닫고 다시 시도하세요.",
  LOCK_FAIL: "다른 Conoti AI 때문이 아닙니다 — 데이터 폴더를 쓸 수 있는지(권한·여유 공간) 확인한 뒤 다시 시도하세요.",
  STEPUP_FAILED:
    "브라우저에서 이 계정에 등록한 패스키(또는 복구 코드)로 다시 확인하세요. 다른 계정·다른 기기의 패스키를 고르지 않았는지도 보세요.",
  PERMIT_UNAVAILABLE: "서버 쪽 일시 문제라 이 PC 에서 바꿀 것은 없습니다. 잠시 뒤 다시 시도하세요.",
};

/** 계정 한도(403 env_limit) — 숫자는 서버가 준 값(`details.limit`·`details.active`)만 */
export const LIMIT = {
  freeTitle: (limit: number) => `무료 요금제에서는 컴퓨터를 ${limit}대 연결할 수 있습니다`,
  proTitle: (limit: number) => `컴퓨터를 ${limit}대까지 연결할 수 있습니다`,
  anyTitle: "연결할 수 있는 컴퓨터 수에 닿았습니다",
  count: (active: number, limit: number) => `지금 ${active}/${limit}`,
  body: "이 컴퓨터는 계정에 연결하지 못했습니다. 폰 연결(QR)은 계속 쓸 수 있습니다.",
  pro: "Pro 로 5대까지",
  proNote: "Pro 구독은 코노티 앱의 구독 화면에서 합니다. 구독한 뒤 이 화면에서 계정 연결을 다시 하세요.",
  replace: "이 컴퓨터로 바꾸기",
  removeOther: "다른 컴퓨터 목록에서 지우기",
} as const;

/** 이어받기(재설치 뒤 예전 자리 쓰기) 확인 시트 */
export const REPLACE = {
  title: "이 컴퓨터로 바꾸기 (이어받기)",
  body: "브라우저에서 코노티에 로그인한 뒤, 이 컴퓨터가 이어받을 예전 컴퓨터를 고릅니다. 예전 컴퓨터의 이름과 자리를 이 컴퓨터가 그대로 씁니다.",
  points: [
    "예전 컴퓨터에 연결돼 있던 폰·브라우저는 'PC 열쇠가 바뀜'을 보고 이 PC 에서 다시 허용받아야 합니다.",
    "이어받기는 컴퓨터마다 하루 1번, 계정마다 30일 안에 5번까지입니다.",
    "데이터 폴더를 지우지 않고 다시 설치했다면 이어받기 없이 그냥 연결해도 같은 자리를 씁니다.",
  ],
  go: "브라우저에서 계속",
} as const;

/** 기기 목록의 연결 경로 배지 — 색이 아니라 아이콘·글자로 구분한다 */
export const PATH = {
  direct: "직접 연결",
  lan: "같은 네트워크",
  relayText: "서버 경유(텍스트만)",
  relay: "서버 경유",
  offline: "연결 안 됨",
  lastSeen: (label: string, when: string) => `마지막 경로: ${label}${when ? ` · ${when}` : ""}`,
  noHistory: "경로 기록 없음",
  why: "왜 서버를 거치나요?",
  hideWhy: "도움말 닫기",
  reasonLabel: "이유",
  reason: {
    noBuild: "이 버전의 Conoti AI 에는 직접 연결 기능이 없습니다",
    pcOff: "이 PC 에서 직접 연결을 꺼 두었습니다(기본값)",
    notBound: "계정 연결이 서버에서 확인되지 않아 직접 연결을 쓰지 않습니다",
    server: "잠시 직접 연결을 쓰지 않습니다(서버 점검)",
    network: "이 네트워크에서는 기기끼리 직접 연결이 되지 않았습니다",
  },
  helpText:
    "계정 기기는 서버를 거칠 때 글(목록·대화·문서·답·예약)만 오가고, 사진을 올리거나 보는 것은 직접 연결일 때만 됩니다. 서버는 암호문을 넘겨 줄 뿐 내용을 읽지 못합니다. 직접 연결은 기기 쪽에서 다시 시도합니다.",
  blocked: (what: "att" | "att_get", n: number, when: string) =>
    `서버 경유 중에 사진을 ${what === "att" ? "보내려다" : "보려다"} 막혔습니다${n > 1 ? `(${n}번)` : ""}${when ? ` · ${when}` : ""} — 직접 연결일 때만 사진이 오갑니다.`,
} as const;

export const DEVICE = {
  seen: (when: string) => `마지막 접속 ${when}`,
  joined: (when: string) => `연결 ${when}`,
  since: (when: string) => `${when}부터`,
  originAccount: "계정 기기",
  originQr: "QR 연결",
  custom: "사용자 지정",
  customOld: "사용자 지정(옛 설정)",
  level: "단계",
  kind: "종류",
  kindConfirmed: (label: string) => `${label}(확정)`,
  kindUnconfirmed: "미확정",
  approvedBy: (name: string | null) => `원격으로 들인 기기 · 들인 기기: ${name ?? "(해제된 기기)"}`,
  approverHeld: "그 기기가 서버에서 보류돼 이 기기는 보기만으로 낮췄습니다",
  approverRemoved: "그 기기는 해제됐습니다",
  expires: (d: number) => `${d}일 안 쓰면 해제`,
  holdTitle: "서버에서 해제돼 멈춰 두었습니다",
  holdBody: "이 기기의 예약은 보내지 않고, 기다리던 답은 PC 확인을 거칩니다. 내가 해제한 것이 아니면 그대로 두거나 연결을 해제하세요.",
  holdReason: { client_revoked: "계정에서 이 기기를 해제함", env_removed: "이 PC 가 계정에서 빠짐", lookup_revoked: "서버 확인 결과 해제됨" } as Record<string, string>,
  holdReasonOther: "서버 신호",
  unhold: "보류 풀기",
  unholdTitle: "보류를 풀까요?",
  unholdBody: "보류를 풀면 이 기기의 예약·답이 다시 PC 규칙대로 처리됩니다. 서버가 정말 해제했다면 다음 연결은 여전히 거절됩니다.",
  remove: "연결 해제",
  removeTitle: (name: string) => `${name} 연결을 해제할까요?`,
  removeBody: "이 기기는 더 이상 이 PC 를 보지 못하고, 이 기기가 건 예약도 거둡니다. 다시 쓰려면 새로 연결해야 합니다.",
  removeChildren: (n: number) => `이 기기가 원격으로 들인 기기 ${n}개도 함께 해제`,
  removed: (name: string) => `${name} 연결을 해제했습니다`,
  removedWith: (name: string, n: number) => `${name} 과(와) 들인 기기 ${n}개를 해제했습니다`,
  pickKindFirst: "권한을 올리려면 먼저 이 기기의 종류(폰·브라우저·데스크톱)를 고르세요",
  kindPick: "종류 고르기",
  kindHint: (label: string) => `기기가 알린 값: ${label} — 참고만 하고 직접 고르세요`,
  raiseTitle: (name: string, level: string) => `${name} — ${level}(으)로 올릴까요?`,
  approve: "기기 관리 권한",
  approveTip:
    "방법 C 로 새 기기 들이기(보기만) · 다른 기기 낮추기·해제 · 허용 확인·질문 답(\"항상 허용\" 포함) · 세션 권한 모드·모델·effort 바꾸기 · 대화 압축·비우기 · 이미지·작업 위임 허용·거부(각각 설정에서 켠 경우 — 기본 켬) — 기기 권한 올리기는 없습니다",
  widenTitle: "기기 관리 권한으로 할 수 있는 일이 늘었습니다(0.14.0)",
  widenBody:
    "아래 강조한 기기는 이 판 전부터 기기 관리 권한이 있었습니다. 이제 그 기기에서 Claude Code 의 허용 확인·질문에 답하고(\"항상 허용\" 규칙 포함 — 폰별 범위 기본 \"모두\"), 세션의 권한 모드(전부 허용 포함)·모델·effort 를 바꾸고, 대화 압축·비우기를 시작하고, 이미지·작업 위임을 허용할 수 있습니다. 원하지 않으면 그 기기의 기기 관리 권한을 끄거나, 설정 › 폰 권한에서 기능별로 끄거나 폰별 범위를 좁히세요.",
  widenAck: "확인했습니다",
  widenRow: "0.14.0 부터 이 권한으로 할 수 있는 일이 늘었습니다 — 위 안내를 확인하세요",
  approveNeeds: "종류를 확정하고 단계가 '기록 관리까지'일 때만 줄 수 있습니다",
  approveTitle: (name: string) => `${name} 에 기기 관리 권한을 줄까요?`,
  approveBody:
    "이 기기에서 새 기기를 (보기만으로) 들이고, 이 기기보다 높지 않은 다른 기기를 낮추거나 해제할 수 있게 됩니다. 또 기본 설정에서는 이 기기로 Claude Code 의 허용 확인·질문에 답하고(\"항상 허용\" 규칙 포함), 세션의 권한 모드(전부 허용 포함)·모델·effort 를 바꾸고, 대화 압축·비우기를 시작하고, 이미지·작업 위임을 허용할 수 있습니다(구독 사용량 차감 · 요청 글이 그 서비스로 전송) — 기능마다 설정 › 폰 권한에서 끌 수 있습니다. 이 기기를 잃으면 그만큼 원격으로 할 수 있으니 폰 잠금을 켜 두세요. 브라우저는 서버가 코드를 내려 줍니다 — 서버가 침해되면 그 브라우저로 다른 기기를 들이거나 해제할 수 있습니다.",
  approveAgainTitle: "정말 줄까요?",
  approveAgainBody: "한 번 더 확인합니다. 기기 관리 권한은 언제든 여기서 끌 수 있습니다.",
  approveGiven: "기기 관리 권한을 줬습니다",
  give: "권한 주기",
  bypass: "전권 세션 바로 전달",
  bypassTip: "전권(권한 확인 없이 실행) 세션이나 권한 모드를 모르는 세션으로 가는 이 기기의 말을 PC 확인 없이 바로 넣습니다",
  bypassTitle: "PC 확인 없이 바로 넣을까요?",
  bypassBody: "전권 세션으로 가는 이 기기의 말이 PC 확인 없이 바로 실행됩니다. 이 기기를 믿을 때만 켜세요.",
  bypassOn: "켜기",
  replyAsk: (by: string | null) => `${by ? `${by} 이(가) 들이면서 ` : ""}'답 보내기'를 청했습니다.`,
  replyAllow: "답 보내기 허용",
  replyIgnore: "무시",
  effLower: (label: string) => `지금은 ${label}(계정 확인 상한)`,
} as const;

/** 새 기기 연결(이 PC 앞에서 여는 화면) */
export const PAIR = {
  openFirst: "폰 연결하기 (QR)",
  openMore: "새 기기 연결 (QR · 코드)",
  regenerate: "다시 만들기",
  close: "닫기",
  left: (t: string) => `${t} 남음`,
  timerLabel: "이 QR·코드를 쓸 수 있는 남은 시간",
  expired: "시간이 지났습니다 — 새로 만들어 주세요.",
  used: "이 QR·코드는 쓰였습니다 — 기기를 더 연결하려면 다시 만드세요.",
  oneMinute: "1분 남았습니다",
  methodA: "QR 찍기",
  methodAText: "코노티 앱 → 홈 → AI 작업 → PC 연결하기에서 이 QR 을 찍으세요.",
  methodB: "코드 입력",
  methodBText: "카메라가 없으면: 새 기기(브라우저·다른 PC)의 코노티 컴퓨터 목록에서 이 PC 를 고르고 아래 12자 코드를 입력하세요.",
  codeLabel: "연결 코드",
  copyCode: "코드 복사",
  copyUri: "연결 주소 복사",
  copied: "복사했습니다",
  copyFail: "복사하지 못했습니다 — 화면의 글을 직접 옮겨 적으세요",
  codeCopied: "코드를 복사했습니다 — 메시지·메일로 보내지 마세요",
  codeWarn: "코드는 이 화면에서 새 기기로 직접 옮겨 적으세요. 메시지·메일로 보내지 마세요.",
  paste: "QR 을 찍을 수 없는 폰은 아래 주소를 복사해 앱의 '코드 붙여넣기'에 넣으세요.",
  after: "어느 방법이든 새 기기가 연결을 청하면 이 PC 에서 종류를 고르고 허용해야 연결됩니다. 새 기기는 기본으로 보기만 할 수 있습니다.",
  attempts: (n: number) => `다른 기기가 ${n}번 시도했습니다 — 코드가 새었을 수 있습니다. 모르는 시도라면 닫고 새로 만드세요.`,
  blocked: "연결 요청 창을 한 시간에 10번 넘게 열어 한 시간 동안 자동으로 거절합니다.",
  // 방법 C
  remoteTitle: "원격 승인 (기기 관리 권한 기기로 들이기)",
  remoteOn:
    "기기 관리 권한을 준 기기(보통 폰)가 새 기기 화면의 QR 을 찍으면, 그 기기는 이 PC 에 '보기만'으로 들어옵니다. 답하기 이상은 이 PC 에서만 올릴 수 있습니다.",
  remoteOff: "원격으로 새 기기 들이기가 꺼져 있습니다 — 이 PC 앞에서 QR·코드로 연결하는 것은 그대로 됩니다.",
  waiting: (n: number) => `들어오기를 기다리는 기기 ${n}/3`,
  waitingNone: "지금 기다리는 기기는 없습니다.",
  waitingBy: (by: string | null) => (by ? `${by} 이(가) 들이는 중` : "들이던 기기가 해제됨"),
  waitingReply: "답하기 요청",
  waitingCancel: "거두기",
  waitingCancelled: "그 제안을 거뒀습니다 — 그 기기는 들어오지 못합니다",
} as const;

/** PC 허용 창(이 PC 앞 사람이 정한다) */
export const ALLOW = {
  titlePair: "새 기기 연결 요청",
  titleClaim: "계정 기기로 바꾸기 요청",
  originAccount: "계정 기기",
  originQr: "QR 연결",
  originNote: { account: "코노티 계정으로 들어오는 기기입니다", qr: "이 PC 의 QR·코드로 들어오는 기기입니다" },
  accountMismatch: "기기가 알린 계정이 이 PC 의 계정과 다릅니다 — 모르는 요청이면 거절하세요.",
  nameAltered: "이 기기 이름에 보이지 않는 글자가 섞여 있어 지웠습니다. 이름만 보고 판단하지 마세요.",
  country: (c: string) => `나라(서버가 알린 값): ${c}`,
  sas: "확인 코드",
  sasNote: "새 기기 화면의 확인 코드가 이 숫자와 같을 때만 허용하세요. 다르면 다른 기기가 끼어든 것이니 거절하세요.",
  kind: "이 기기의 종류",
  kindNote: "기기·서버가 알린 값으로 미리 고르지 않습니다 — 직접 고르기 전에는 [허용]을 누를 수 없습니다.",
  hint: (h: string) => `${h} — 참고만 하고 직접 고르세요.`,
  hintDevice: (k: string) => `기기가 알린 값: ${k}`,
  hintServer: (k: string) => `서버가 알린 값: ${k}`,
  hintNone: "직접 고르세요.",
  level: "이 기기에 허용할 것",
  levelNote: "새 기기는 기본으로 보기만 할 수 있습니다. 답을 보내게 하려면 여기서 고르세요 — 나중에 설정 → 폰 연결에서도 바꿀 수 있습니다.",
  claimNote:
    "이 기기는 지금 QR 로 연결돼 있습니다. 계정 기기가 되면 서버를 거칠 때는 글만 오가고(사진은 직접 연결일 때), 이 컴퓨터가 계정에서 정지되거나 빠지면 이 연결도 멈춥니다 — 그때는 QR 로 다시 연결하면 됩니다.",
  claimDrops: "지금 켜 둔 권한 중 단계에 맞지 않는 것(예: 기록 관리)은 꺼집니다.",
  danger: "모르는 기기이거나 확인 코드가 다르면 허용하지 마세요. 허용한 기기는 고른 단계만큼 이 PC 의 세션을 보고 조작할 수 있습니다.",
  allow: "허용",
  deny: "거절",
  pickFirst: "먼저 이 기기의 종류를 고르세요",
  autoDeny: (s: number) => `${s}초 뒤 자동으로 거절`,
  allowed: (name: string, claim: boolean) => `${name} 을(를) ${claim ? "계정 기기로 바꿨습니다" : "연결했습니다"}`,
  denied: "요청을 거절했습니다",
} as const;

/** 직접 연결 설정 노출 — 빌드에 기능이 없으면 이 문구도 보이지 않는다 */
export const P2P = {
  label: "직접 연결 허용 (기본 꺼짐)",
  note:
    "켜면 같은 계정 기기와 서버를 거치지 않는 직접 연결을 시도하고, 직접 연결일 때는 사진도 오갑니다. 안 되면 서버를 거쳐 글만 주고받습니다. 이 기능은 연결 실험·퍼즈·보안 리뷰를 통과한 빌드에만 들어 있습니다.",
  onTitle: "직접 연결을 켤까요?",
  onBody:
    "직접 연결 중에는 상대 기기와 이 PC 가 서로의 공인 IP 주소를 알게 됩니다(서버는 연결 정보만 넘기고 내용은 보지 못합니다). 서버가 점검 중이면 켜 두어도 잠시 서버 경유로 돌아갑니다.",
  on: "켜기",
  stateOn: "이 PC 쪽 조건은 갖춰졌습니다 — 기기마다 실제 경로는 기기 목록의 배지로 봅니다",
  stateWhy: (reason: string) => `지금은 쓰지 않음 — ${reason}`,
} as const;

/** 보안 알림 기록(설정 → 계정 → 코노티 계정) — 이 PC 에서 본 것만, 최근 것부터 */
export const ALERTS = {
  title: "보안 알림",
  unreadMark: "읽지 않음 · ",
  unread: (n: number) => `읽지 않음 ${n}`,
  empty: "아직 받은 보안 알림이 없습니다.",
  markRead: "모두 읽음",
  clear: "기록 지우기",
  more: (n: number) => `${n}건 더 보기`,
  less: "접기",
  note: "계정에서 빠짐·정지·열쇠 재사용·복제본 의심·시계 오류와 원격 기기 관리를 이 PC 에 최근 30건까지 남깁니다.",
  deviceHold: (name: string) => ["서버에서 기기 연결이 해제됐습니다", `${name} — 멈춰 두었습니다. 기기 목록에서 해제하거나 보류를 풀 수 있습니다.`] as const,
  deviceAdded: (name: string, by: string) => ["원격으로 새 기기가 들어왔습니다", `${name}(보기만) — ${by} 이(가) 들였습니다. 종류와 권한은 기기 목록에서 정합니다.`] as const,
  remoteAdmin: (by: string, op: string, target: string | null) =>
    ["원격 기기 관리", `${by} 이(가) ${target ? `${target} — ` : ""}${op}`] as const,
  op: { offer_bind: "새 기기 들이기를 시작했습니다", unpair: "스스로 연결을 해제했습니다", revoke: "다른 기기를 해제했습니다", lower: "다른 기기의 권한을 낮췄습니다" } as Record<
    string,
    string
  >,
  opOther: "기기를 바꿨습니다",
} as const;

/** 앱 안 팝업(요금제·보안·등록 요청) 보조 문구 */
export const SHEET = { cancel: "취소" } as const;

export const NOTICE = {
  graceLeft: (left: string) => `남은 시간 ${left}`,
  openedBrowser: "브라우저에서 컴퓨터 목록을 열었습니다",
} as const;

export const KIND_TEXT: Record<DeviceKind, string> = { phone: "폰", web: "브라우저", desktop: "데스크톱", unknown: "모름" };
