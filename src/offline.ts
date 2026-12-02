// 오프라인 스위치(환경변수 AI_INBOX_OFFLINE — Rust `net_gate.rs`)의 화면 쪽 판단.
// 막는 일은 Rust 가 진입점마다 한다(이 파일은 안내 띠와 자동 켜짐을 정할 뿐 — 여기가 틀려도 바깥 연결은 열리지 않는다).
// 값은 앱이 켤 때 고정이라 화면은 한 번만 묻는다.

/** 환경변수 이름(문서화된 이름) */
export const OFFLINE_ENV = "AI_INBOX_OFFLINE";

/** 설정·[폰] 창의 안내 띠 머리 */
export const OFFLINE_BAND = "오프라인 모드(환경변수)";

/** 안내 띠 본문 */
export const OFFLINE_BAND_DETAIL = `업데이트 확인·폰 연결·코노티 계정·모델 호출·위임 실행 같은 바깥 연결을 시작하지 않습니다. ${OFFLINE_ENV} 없이 다시 실행하면 돌아옵니다.`;

/**
 * [폰] 창을 열자마자 QR 을 만들까(폰 연결이 꺼져 있으면 켠다 — `relay_new_offer`).
 * 오프라인 스위치가 켜져 있거나 아직 모르면(`null` — 묻는 중) 만들지 않는다. 그 밖은 지금 규칙 그대로:
 * 자동 열기를 쓰는 창 · 이 창에서 아직 안 했음 · 상태를 읽음 · 열린 제안 없음 · 연결한 폰 없음.
 */
export function shouldAutoOffer(p: {
  autoOffer: boolean;
  autoDone: boolean;
  offline: boolean | null;
  loaded: boolean;
  hasOffer: boolean;
  devices: number;
}): boolean {
  if (p.offline !== false) return false;
  return p.autoOffer && !p.autoDone && p.loaded && !p.hasOffer && p.devices === 0;
}
