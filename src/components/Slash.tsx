import { useCallback, useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { writeText } from "@tauri-apps/plugin-clipboard-manager";
import { Eraser, LoaderCircle, Minimize2, TriangleAlert, X } from "lucide-react";
import { api, type ClearOverview, type SlashCmd, type SlashView } from "../api";
import { CMD_LABEL, jobLine, SRC_LABEL, type SlashEntry } from "../slash";
import { TopLayer } from "./TopLayer";
import { quiet } from "../quiet";

type Toast = (m: string) => void;

/**
 * 한 세션의 세션 명령 상태 — 목록(가능 여부·`/` 목록·마지막 명령)을 읽고, 시작하고, 비우기 확인 창을 연다.
 * 시작·끝은 `slash-changed`(백엔드 알림)로, 세션 상태 변화(쉬다 일하다)는 `inbox-changed` 로 다시 읽는다.
 */
export function useSlash(sid: string, toast: Toast) {
  const [view, setView] = useState<SlashView | null>(null);
  const [confirm, setConfirm] = useState(false);
  const [hidden, setHidden] = useState<string | null>(null);
  const sidRef = useRef(sid);
  sidRef.current = sid;
  const load = useCallback(() => {
    const want = sid;
    api
      .slashList(want)
      .then((v) => {
        if (sidRef.current === want) setView(v);
      })
      .catch(() => {
        if (sidRef.current === want) setView(null);
      });
  }, [sid]);
  useEffect(() => {
    setView(null);
    setConfirm(false);
    load();
    const un1 = listen<{ sid: string; cmd: SlashCmd; phase: string }>("slash-changed", (e) => {
      if (e.payload.sid !== sidRef.current) return;
      load();
      if (e.payload.phase === "done") toast(e.payload.cmd === "compact" ? "대화를 압축했습니다" : "대화를 비웠습니다 — 새 대화로 이어 갈 수 있습니다");
      if (e.payload.phase === "failed") toast(`${CMD_LABEL[e.payload.cmd]}에 실패했습니다 — 대화 위 띠에서 까닭을 보세요`);
    });
    const un2 = listen("inbox-changed", load);
    return () => {
      un1.then((f) => f());
      un2.then((f) => f());
    };
  }, [sid, load, toast]);

  const run = useCallback(
    async (cmd: SlashCmd, confirmed = false) => {
      const it = view?.cmds.find((c) => c.cmd === cmd);
      if (it && !it.ok) {
        // 터미널 세션은 명령 글을 복사해 둔다 — 터미널에 붙여 넣기만 하면 된다
        if (it.why === "cmd_terminal") {
          await writeText(cmd === "compact" ? "/compact" : "/clear").catch(quiet("명령 글 복사"));
          toast(`${it.note ?? "터미널에서 직접 입력하세요"} — 명령 글을 복사했습니다`);
        } else toast(it.note ?? "지금은 할 수 없습니다");
        return;
      }
      if (cmd === "clear" && !confirmed) {
        setConfirm(true);
        return;
      }
      try {
        await api.slashRun(sid, cmd, confirmed);
        setConfirm(false);
        setHidden(null);
        load();
      } catch (e) {
        toast(String(e));
        load();
      }
    },
    [sid, view, toast, load],
  );

  // 끝난 띠는 닫을 수 있다(같은 명령의 새 결과가 오면 다시 보인다)
  const job = view?.job && !(hidden && view.job.at === hidden && view.job.phase !== "running") ? view.job : null;
  return { view, job, run, confirm, closeConfirm: () => setConfirm(false), dismiss: () => setHidden(view?.job?.at ?? null), reload: load };
}

export type SlashState = ReturnType<typeof useSlash>;

/** 대화 머리 아래 띠 — "압축 중…" · "압축됨 · 21.3k → 3.1k 토큰" · 실패 까닭 · 비운 뒤 새 대화 열기 */
export function SlashBar({ s, onOpenSession }: { s: SlashState; onOpenSession: (sid: string) => void }) {
  const j = s.job;
  if (!j) return null;
  const Icon = j.cmd === "compact" ? Minimize2 : Eraser;
  return (
    <div className={`slash-bar ph-${j.phase}`} role="status" aria-live="polite">
      {j.phase === "running" ? <LoaderCircle size={14} className="spin" aria-hidden /> : j.phase === "failed" ? <TriangleAlert size={14} aria-hidden /> : <Icon size={14} aria-hidden />}
      <span>{jobLine(j)}</span>
      {j.phase === "done" && j.new_sid && (
        <button className="more" onClick={() => onOpenSession(j.new_sid!)}>
          새 대화 열기
        </button>
      )}
      {j.phase !== "running" && (
        <button className="icon-btn" title="닫기" aria-label="닫기" onClick={s.dismiss}>
          <X size={13} />
        </button>
      )}
    </div>
  );
}

const DEFAULT_LABEL: Record<string, string> = { purge: "삭제 예약", keep: "이력으로 보관", ask: "매번 묻기" };

/** 대화 비우기(/clear) 확인 — 되돌릴 수 없음을 알리고, 옛 대화가 따를 처리를 보인다. 기본 초점은 [취소] */
export function ClearConfirm({ s, name }: { s: SlashState; name: string }) {
  const [ov, setOv] = useState<ClearOverview | null>(null);
  const [busy, setBusy] = useState(false);
  const cancel = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    api.clearOverview().then(setOv).catch(() => setOv(null));
    cancel.current?.focus();
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        s.closeConfirm();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [s]);
  const bg = s.view?.where === "bg";
  return (
    <TopLayer>
      <div className="modal-back urgent" role="presentation">
        <div className="modal slash-dlg" role="alertdialog" aria-modal="true" aria-labelledby="slash-clear-title" aria-describedby="slash-clear-desc">
          <h3 id="slash-clear-title" className="img-req-head">
            <Eraser size={18} aria-hidden /> 대화 비우기 (/clear)
          </h3>
          <div id="slash-clear-desc" className="auto-warn" role="alert">
            <strong className="auto-warn-title">「{name}」의 대화 맥락을 비우고 같은 폴더에서 새 대화를 시작합니다.</strong>
            <ol>
              <li>비운 대화는 이 세션으로 되돌릴 수 없습니다 — 이어서 보낼 말은 새 대화로 가야 합니다.</li>
              <li>
                옛 대화 기록은 Claude Code 에 남아(기본 30일) 터미널의 /resume 으로 다시 열 수 있고, 이 앱에서는 "/clear 로 끝난 대화" 설정(지금:{" "}
                <strong>{ov ? DEFAULT_LABEL[ov.default_state] ?? ov.default_state : "…"}</strong>)을 따릅니다.
              </li>
              {bg && <li>쉬고 있는 백그라운드 세션은 멈춘 뒤 비웁니다.</li>}
              <li>모델을 부르지 않습니다(구독 사용량 없음).</li>
            </ol>
          </div>
          <div className="rm-actions rm-actions-start">
            <button
              className="btn danger"
              disabled={busy}
              onClick={async () => {
                setBusy(true);
                await s.run("clear", true);
                setBusy(false);
              }}
            >
              대화 비우기
            </button>
            <button ref={cancel} className="btn" onClick={s.closeConfirm}>
              취소
            </button>
          </div>
        </div>
      </div>
    </TopLayer>
  );
}

/** 입력창 `/` 목록 — 명령(위) · 스킬(아래). 고르는 동작은 입력창이 정한다 */
export function SlashSuggest({ entries, pick, onPick }: { entries: SlashEntry[]; pick: number; onPick: (e: SlashEntry) => void }) {
  if (!entries.length) return null;
  return (
    <ul className="tag-suggest slash-suggest" role="listbox" aria-label="명령·스킬">
      {entries.map((e, i) => (
        <li
          key={e.kind === "cmd" ? `c:${e.cmd}` : `s:${e.skill.name}`}
          role="option"
          aria-selected={i === pick}
          aria-disabled={e.kind === "cmd" && !e.ok}
          className={`${i === pick ? "on" : ""} ${e.kind === "cmd" && !e.ok ? "off" : ""}`}
          title={e.kind === "cmd" ? (e.ok ? undefined : e.note) : e.skill.desc}
          onMouseDown={(ev) => {
            ev.preventDefault(); // 입력창의 포커스를 잃지 않게
            onPick(e);
          }}
        >
          {e.kind === "cmd" ? (
            <>
              {e.cmd === "compact" ? <Minimize2 size={13} aria-hidden /> : <Eraser size={13} aria-hidden />}
              <span className="ss-name">/{e.cmd}</span>
              <span className="ss-desc">{CMD_LABEL[e.cmd]}{e.ok ? "" : " — 지금은 안 됨"}</span>
            </>
          ) : (
            <>
              <span className="ss-name">{e.skill.insert.trim()}</span>
              <span className="ss-desc">{e.skill.desc}</span>
              <span className="ts-n">{SRC_LABEL[e.skill.src]}</span>
            </>
          )}
        </li>
      ))}
      <li className="ss-hint" role="presentation" aria-hidden>
        명령은 이 PC 가 실행 · 스킬은 말로 보내면 세션이 그 스킬을 씁니다
      </li>
    </ul>
  );
}
