import { Globe, HelpCircle, Monitor, Smartphone } from "lucide-react";
import type { DeviceKind, DeviceLevel } from "../api";

/** 기기 종류 아이콘 — 이름만으로 판단하지 않게 이름 옆에 늘 같이 그린다 */
export function KindIcon({ kind, size = 14 }: { kind: DeviceKind | null; size?: number }) {
  switch (kind) {
    case "phone":
      return <Smartphone size={size} aria-label="폰" />;
    case "web":
      return <Globe size={size} aria-label="브라우저" />;
    case "desktop":
      return <Monitor size={size} aria-label="데스크톱" />;
    default:
      return <HelpCircle size={size} aria-label="종류 모름" />;
  }
}

export const KIND_LABEL: Record<DeviceKind, string> = { phone: "폰", web: "브라우저", desktop: "데스크톱", unknown: "모름" };

export const LEVELS: { value: DeviceLevel; label: string; note: string }[] = [
  { value: "view", label: "보기만", note: "목록·대화·문서 보기, 읽음 표시" },
  { value: "reply", label: "답 보내기", note: "+ 세션에 답(= 원격 명령)·이미지 올리기" },
  { value: "schedule", label: "예약까지", note: "+ 예약 전송(정한 시각에 무인 실행)" },
  { value: "manage", label: "기록 관리까지", note: "+ 보관·고정·기록에서 지우기·정리·태그 편집" },
];

export const LEVEL_LABEL: Record<DeviceLevel, string> = { view: "보기만", reply: "답 보내기", schedule: "예약까지", manage: "기록 관리까지" };

const RANK: Record<DeviceLevel, number> = { view: 0, reply: 1, schedule: 2, manage: 3 };

export function levelAbove(a: DeviceLevel, b: DeviceLevel) {
  return RANK[a] > RANK[b];
}

/** 예약·기록 관리로 올릴 때의 경고(설계 §5-2 — 올리기는 PC 사람만, 경고와 함께) */
export function raiseWarning(level: DeviceLevel): string | null {
  if (level === "schedule") return "예약은 정한 시각에 이 PC 의 세션에서 사람 없이 실행됩니다. 이 기기를 믿을 때만 켜세요.";
  if (level === "manage") return "기록 관리까지 주면 이 기기에서 이 PC 의 기록을 보관·지우기할 수 있습니다. 이 기기를 믿을 때만 켜세요.";
  return null;
}

/** 종류 고르기 — 미리 선택하지 않는다(기기·서버가 알린 값은 글로만). 고르기 전에는 value 가 null */
export function KindPicker({ value, onChange, name }: { value: DeviceKind | null; onChange: (k: DeviceKind) => void; name: string }) {
  return (
    <div className="kind-pick" role="radiogroup" aria-label="기기 종류">
      {(["phone", "web", "desktop"] as DeviceKind[]).map((k) => (
        <label key={k} className={`kind-opt${value === k ? " on" : ""}`}>
          <input type="radio" name={name} checked={value === k} onChange={() => onChange(k)} />
          <KindIcon kind={k} /> {KIND_LABEL[k]}
        </label>
      ))}
    </div>
  );
}
