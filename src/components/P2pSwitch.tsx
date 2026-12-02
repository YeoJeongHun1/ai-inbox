import type { RelayStatus } from "../api";
import { P2P, PATH } from "../remoteText";
import { useConfirm } from "./RemoteSheet";

/**
 * 직접 연결 허용(설정 `remote.p2p`, 0.12.0 기본 꺼짐). **빌드에 기능이 있을 때만 그린다**(부르는 쪽이 `p2p_build` 로 거른다).
 * 켜는 조건(연결 실험·퍼즈·리뷰·출시 판단)은 빌드가 정하고, 이 스위치는 그 빌드 안에서 사람이 고르는 설정일 뿐이다 —
 * 실제로 켜지는지는 Rust `p2p_enabled`(빌드 ∧ 이 설정 ∧ 계정 묶음 ∧ 서버 허용 ∧ 기기 허가증)가 정한다. 켤 때 한 번 더 묻는다.
 */
export function P2pSwitch({ remote, onSet }: { remote: RelayStatus["remote"]; onSet: (on: boolean) => void }) {
  const [sheet, ask] = useConfirm();
  const why = !remote.env_bound ? PATH.reason.notBound : !remote.p2p_server ? PATH.reason.server : null;
  return (
    <div data-set-id="phone-p2p">
      <label className="check">
        <input
          type="checkbox"
          checked={remote.p2p}
          onChange={async (e) => {
            const on = e.target.checked;
            if (on && !(await ask({ title: P2P.onTitle, body: P2P.onBody, confirm: P2P.on })).ok) return;
            onSet(on);
          }}
        />
        {P2P.label}
      </label>
      <p className="set-note small rm-tight">{P2P.note}</p>
      {remote.p2p && <p className="set-note small rm-tight">{why ? P2P.stateWhy(why) : P2P.stateOn}</p>}
      {sheet}
    </div>
  );
}
