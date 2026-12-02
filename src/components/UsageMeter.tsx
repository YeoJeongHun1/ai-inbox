import { useCallback, useEffect, useState } from "react";
import { writeText } from "@tauri-apps/plugin-clipboard-manager";
import { Copy, RotateCcw } from "lucide-react";
import { api, type UsageLocal, type UsageTool } from "../api";
import { cellOf, shownKeys, shownTools, statusLine, TOOL_LABEL, USAGE_EVENT, windowShort } from "../usage";

/** 1분마다 · 창에 돌아올 때 · 설정이 바뀔 때 다시 읽는다(파일 읽기는 Rust 쪽이 바뀐 부분만) */
function useUsage(): [UsageLocal | null, number, () => void] {
  const [d, setD] = useState<UsageLocal | null>(null);
  const [now, setNow] = useState(() => Date.now());
  const load = useCallback(() => {
    api
      .usageLocal()
      .then((v) => {
        setD(v);
        setNow(Date.now());
      })
      .catch(() => setD(null));
  }, []);
  useEffect(() => {
    load();
    const t = window.setInterval(load, 60_000);
    const onFocus = () => load();
    window.addEventListener("focus", onFocus);
    window.addEventListener(USAGE_EVENT, onFocus);
    return () => {
      window.clearInterval(t);
      window.removeEventListener("focus", onFocus);
      window.removeEventListener(USAGE_EVENT, onFocus);
    };
  }, [load]);
  return [d, now, load];
}

/** 도구 한 줄 — 보고된 창만 칸을 만든다. 창이 하나면 그 칸이 줄을 다 쓴다(빈 칸을 남기지 않는다) */
function Row({ tool, now }: { tool: UsageTool; now: number }) {
  const keys = shownKeys(tool);
  return (
    <div className="um-row">
      <span className="um-tool">{TOOL_LABEL[tool.tool]}</span>
      {keys.map((k) => {
        const c = cellOf(tool, k, now);
        return (
          <span key={k} className={`um-cell ${c.state}${keys.length === 1 ? " solo" : ""}`} role="img" title={c.title} aria-label={c.title}>
            <span className="um-k" aria-hidden>{windowShort(k, tool[k])}</span>
            <span className="um-bar" aria-hidden>
              {c.left !== null && <i className={c.level ?? ""} style={{ width: `${c.left}%` }} />}
            </span>
            <span className="um-v">{c.text}</span>
            {c.until && (
              <span className="um-r">
                <RotateCcw size={9} strokeWidth={2.5} aria-hidden />
                {c.until}
              </span>
            )}
          </span>
        );
      })}
    </div>
  );
}

/** 그리기만(시험이 SSR 로 본다) — 값이 있는 도구만 */
export function UsageRows({ tools, now }: { tools: UsageTool[]; now: number }) {
  if (tools.length === 0) return null;
  return (
    <div className="usage-meter" role="group" aria-label="구독 사용량 (남은 비율)">
      {tools.map((t) => (
        <Row key={t.tool} tool={t} now={now} />
      ))}
    </div>
  );
}

/** 사이드바 아래 두 줄 — 표시를 끄면·값이 없으면 아무것도 그리지 않는다 */
export function UsageMeter() {
  const [d, now] = useUsage();
  return <UsageRows tools={d?.show ? shownTools(d.view) : []} now={now} />;
}

/** 설정 › 위임·사용량 › 구독 사용량 */
export function UsageSettings({ toast }: { toast: (m: string) => void }) {
  const [d, now, load] = useUsage();
  const set = async (key: "usage_show" | "usage_phone", on: boolean) => {
    try {
      await api.setSetting(key, on ? 1 : 0);
      window.dispatchEvent(new Event(USAGE_EVENT));
      load();
    } catch (e) {
      toast(String(e));
    }
  };
  const tool = (t: UsageTool["tool"]) => d?.view?.tools.find((x) => x.tool === t);
  return (
    <section className="set">
      <h3>구독 사용량</h3>
      {/* 무엇을 읽는지 — 접지 않는다(Note.tsx 원칙) */}
      <p className="set-note">
        Claude Code 와 Codex 가 이미 받아 둔 <strong>사용률·초기화 시각</strong>을 이 PC 의 파일에서만 읽어 사이드바 아래에 보입니다(막대 = 남은 비율).
        로그인 토큰이나 대화 내용은 읽지 않고, 사용량을 묻는 네트워크 요청도 하지 않습니다. 값은 그 도구를 마지막으로 쓴 때의 것이라 "N분 전 기준"으로 보이고,
        같은 한도를 쓰는 웹·다른 기기 사용분은 반영되지 않습니다.
      </p>
      <p className="set-note">
        5시간·주간 한도 중 <strong>그 도구가 알려 준 것만</strong> 보입니다. 5시간 한도가 없는 플랜이면 주간만 보이고, 한도 값이 더는 오지 않으면 그 칸도 사라집니다.
      </p>
      <label className="check" data-set-id="usage-show">
        <input type="checkbox" checked={!!d?.show} disabled={!d} onChange={(e) => set("usage_show", e.target.checked)} />
        사이드바에 Claude·Codex 사용량 보이기
      </label>
      <label className="check" data-set-id="usage-phone">
        <input type="checkbox" checked={!!d?.show && !!d?.phone} disabled={!d?.show} onChange={(e) => set("usage_phone", e.target.checked)} />
        폰(코노티)에도 보이기 — 종단간 암호화 연결로 숫자만 보냅니다
      </label>
      {d?.show && (
        <dl className="kv" data-set-id="usage-status">
          <dt>Claude</dt>
          <dd className={tool("claude")?.src ? "ok" : "warn"}>{statusLine(tool("claude"), now)}</dd>
          <dt>Codex</dt>
          <dd className={tool("codex")?.src ? "ok" : "warn"}>{statusLine(tool("codex"), now)}</dd>
        </dl>
      )}
      {d?.show && (
        <div data-set-id="usage-claude">
          <p className="set-note">
            Claude Code 는 사용량을 <strong>상태줄 명령</strong>에만 넘깁니다. 상태줄 스크립트(bash)의 <code>input=$(cat)</code> 다음 줄에 아래 한 줄을 넣으면 앱이
            숫자(사용률·초기화 시각)만 기록합니다 — 상태줄 출력은 그대로입니다. Claude Code 의 <code>/usage</code> 를 열었을 때 남는 값도 함께 봅니다.
          </p>
          <div className="usage-tap">
            <code>{d.tap_line}</code>
            <button
              className="icon-btn"
              title="한 줄 복사"
              aria-label="상태줄에 넣을 한 줄 복사"
              onClick={async () => {
                try {
                  await writeText(d.tap_line);
                  toast("복사했습니다 — 상태줄 스크립트의 input=$(cat) 다음 줄에 붙여 넣으세요");
                } catch (e) {
                  toast(String(e));
                }
              }}
            >
              <Copy size={14} />
            </button>
          </div>
        </div>
      )}
    </section>
  );
}
