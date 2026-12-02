// 원격 화면 일러스트(design-assets-request/out 납품본 사본 — 글자 없는 SVG, 문구는 화면이 얹는다). 번호는 ASSETS-DELTA 의 B 번호
import accountLink from "../assets/remote/account-link.svg"; // B11
import accountUnlinked from "../assets/remote/account-unlinked.svg"; // B28
import allowlistOnly from "../assets/remote/allowlist-only.svg"; // B23
import approveByPhone from "../assets/remote/approve-by-phone.svg"; // B16
import approveCodeEntry from "../assets/remote/approve-code-entry.svg"; // B15
import approveQrScan from "../assets/remote/approve-qr-scan.svg"; // B14
import connectFailed from "../assets/remote/connect-failed.svg"; // B12
import desktopSignin from "../assets/remote/desktop-signin-browser.svg"; // B29
import deviceApprovalCompact from "../assets/remote/device-approval-compact.svg"; // B7 간소판
import deviceOnHold from "../assets/remote/device-on-hold.svg"; // B41
import deviceRevoked from "../assets/remote/device-revoked.svg"; // B24
import envKeepChoose from "../assets/remote/env-keep-choose.svg"; // B45
import envLimitReached from "../assets/remote/env-limit-reached.svg"; // B44
import envReplace from "../assets/remote/env-replace.svg"; // B46
import envSuspended from "../assets/remote/environment-suspended.svg"; // B43
import keyChanged from "../assets/remote/key-changed-warning.svg"; // B25
import kindConfirm from "../assets/remote/kind-confirm.svg"; // B37
import relayTextOnly from "../assets/remote/relay-text-only.svg"; // B30
import securityAlert from "../assets/remote/security-alert.svg"; // B40
import waitingApproval from "../assets/remote/waiting-approval.svg"; // B17

const ART = {
  accountLink,
  accountUnlinked,
  allowlistOnly,
  approveByPhone,
  approveCodeEntry,
  approveQrScan,
  connectFailed,
  desktopSignin,
  deviceApprovalCompact,
  deviceOnHold,
  deviceRevoked,
  envKeepChoose,
  envLimitReached,
  envReplace,
  envSuspended,
  keyChanged,
  kindConfirm,
  relayTextOnly,
  securityAlert,
  waitingApproval,
} as const;

export type ArtName = keyof typeof ART;

/** 장식용 그림(뜻은 옆 글이 전한다 — 화면 낭독기는 건너뛴다). 크기는 가로 px(4:3) */
export function RemoteArt({ name, size = 120, className }: { name: ArtName; size?: number; className?: string }) {
  return (
    <img
      className={`rm-art${className ? ` ${className}` : ""}`}
      src={ART[name]}
      alt=""
      aria-hidden="true"
      width={size}
      height={Math.round((size * 3) / 4)}
      draggable={false}
    />
  );
}
