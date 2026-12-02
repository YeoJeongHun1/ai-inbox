import { useEffect, useState } from "react";
import { api, type PermitOffer } from "../api";

interface Props {
  toast: (m: string) => void;
  /** 훅 상태가 바뀌었다(설치했으면 사이드바 훅 줄을 다시 그린다) */
  onChanged: () => void;
}

/** 허용 확인 훅 자동 맞추기(기본 켬 · 0.14.0) — 띠는 두 경우에만 보인다.
 * 1. 알림(`notice`): 저장값 없이(기본으로) 앱이 켜질 때 permit 한 줄을 맞췄다 — settings.json 을 고친 일이라 한 번 알린다.
 *    [확인] = 켬으로 남긴다 · [앞으로 맞추지 않기] = 끔(다시 묻지 않음)
 * 2. 질문(`ask`): 맞춰야 하는데 저장값이 없고 시작 때 맞추지 못했다(파일이 동시에 바뀜 등). [맞추기] · [묻지 않기]
 * 우리 훅을 설치하지 않은 사람에게는 어느 쪽도 보이지 않는다. 설정 → Claude Code·Codex 의 "허용 확인 훅 자동으로 맞추기"에서 언제든 끌 수 있다 */
export function PermitOfferBar({ toast, onChanged }: Props) {
  const [offer, setOffer] = useState<PermitOffer | null>(null);
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    const load = () =>
      api
        .permitOffer()
        .then(setOffer)
        .catch(() => setOffer(null));
    load();
    // 시작 때 맞추기는 배경에서 돈다 — 조금 뒤 한 번 더 보아 방금 맞춘 알림을 보인다
    const t = window.setTimeout(load, 6000);
    return () => window.clearTimeout(t);
  }, []);
  if (!offer?.ask && !offer?.notice) return null;
  const answer = async (yes: boolean) => {
    setBusy(true);
    try {
      const wasAsk = offer.ask;
      const st = await api.permitConsent(yes);
      setOffer({ ...offer, ask: false, notice: false, auto: yes, on: yes });
      if (yes) {
        toast(
          st.permit_missing || st.permit_outdated
            ? "허용 확인 훅을 맞추지 못했습니다 — 설정 → Claude Code 훅에서 [다시 설치]를 눌러 주세요"
            : wasAsk
              ? "허용 확인 훅을 맞췄습니다 — 몇 초 안에 실행 중인 세션도 다시 읽습니다"
              : "허용 확인 훅 자동 맞추기를 켜 두었습니다",
        );
      } else {
        toast("앞으로 맞추지 않습니다 — 설정 → Claude Code·Codex 에서 다시 켜거나 [다시 설치]로 맞출 수 있습니다");
      }
      onChanged();
    } catch (e) {
      toast(String(e));
    } finally {
      setBusy(false);
    }
  };
  if (offer.notice && !offer.ask) {
    return (
      <div className="update-bar" role="status" data-permit-offer="notice">
        <p>
          <strong>허용 확인 훅을 자동으로 맞췄습니다.</strong> 설치해 둔 Claude Code 훅 가운데 이 앱의 허용 확인 훅 한 줄만 settings.json 에서 지금 앱으로 바꿨습니다(다른 훅·설정은
          그대로 · 처음 바꾸기 전 사본은 settings.json.ai-inbox-backup). 이 자동 맞추기는 기본으로 켜져 있고 설정 → Claude Code·Codex 에서 끌 수 있습니다.
        </p>
        <div className="update-actions">
          <button className="btn primary" disabled={busy} onClick={() => answer(true)}>
            확인
          </button>
          <button className="btn" disabled={busy} onClick={() => answer(false)}>
            앞으로 맞추지 않기
          </button>
        </div>
      </div>
    );
  }
  return (
    <div className="update-bar" role="status" data-permit-offer={offer.reason ?? ""}>
      <p>
        <strong>허용 확인 훅{offer.reason === "missing" ? "이 빠져 있습니다" : "이 옛 꼴입니다"}.</strong>{" "}
        {offer.reason === "missing"
          ? "Claude Code 의 허용 확인·질문 창이 앱(과 폰)으로 오지 않습니다."
          : "앱이 답을 기다리는 동안 훅이 먼저 끝날 수 있습니다."}{" "}
        지금 맞추고, 앞으로 앱이 켜질 때(업데이트 뒤 포함)도 자동으로 맞출까요? settings.json 의 이 앱 허용 확인 훅 한 줄만 바꿉니다.
      </p>
      <div className="update-actions">
        <button className="btn primary" disabled={busy} onClick={() => answer(true)}>
          맞추기
        </button>
        <button className="btn" disabled={busy} onClick={() => answer(false)}>
          묻지 않기
        </button>
      </div>
    </div>
  );
}
