import { useEffect, useState } from "react";
import { writeText } from "@tauri-apps/plugin-clipboard-manager";
import { ChevronDown, ChevronRight, Copy, Mic, Trash2 } from "lucide-react";
import { api, type ToastFn, type VoiceNote, type VoiceTurn } from "../api";
import { tryCopy } from "../clipboard";
import { clock } from "../format";
import { canAttach, minutesText, refChip, roleLabel, transcriptText } from "../voice";

/** 펼친 받아쓰기 — 한 말 한 줄. 폰이 보낸 글이라 서식 없는 글자로만(링크·그림·마크다운 없음) */
export function VoiceTurns({ turns }: { turns: VoiceTurn[] }) {
  return (
    <ol className="voice-turns">
      {turns.map((t) => (
        <li key={t.i} className={`vt vt-${t.role}`}>
          <span className="vt-who">{roleLabel(t.role)}</span>
          <span className="vt-text">{t.text}</span>
        </li>
      ))}
    </ol>
  );
}

/** 카드 머리 한 줄 — 음성 대화 · 시각 · N턴 · 길이 · 보낸 기기 · 진행 중 */
export function voiceMeta(n: VoiceNote): string {
  const parts = [clock(n.started_at), `${n.n_turns}턴`, minutesText(n.started_at, n.last_at)];
  if (n.device_name) parts.push(n.device_name);
  return parts.join(" · ");
}

/** 대화 화면의 "음성 대화" 카드 — 폰에서 그 세션을 두고 나눈 음성 대화의 받아쓰기(이 PC 에만 저장). 처음엔 접혀 있고 펼칠 때 턴을 받는다.
 *  끝난 대화는 다음 요청에 참고로 한 번 붙는다(칩) — [붙이지 않기]·[다음 요청에 붙이기]·[지우기] */
export function VoiceCard({
  note,
  toast,
  initialTurns,
  onChanged,
}: {
  note: VoiceNote;
  toast: ToastFn;
  initialTurns?: VoiceTurn[];
  /** 붙이기 상태를 바꾸거나 지웠다 — 목록을 다시 받는다 */
  onChanged?: () => void;
}) {
  const [open, setOpen] = useState(!!initialTurns);
  const [turns, setTurns] = useState<VoiceTurn[] | null>(initialTurns ?? null);
  const [more, setMore] = useState(false);
  const [err, setErr] = useState(false);

  const loadFrom = async (from: number) => {
    try {
      const p = await api.voiceTurns(note.id, from, 200);
      setTurns((prev) => (from === 0 ? p.turns : [...(prev ?? []), ...p.turns]));
      setMore(p.more);
      setErr(false);
    } catch {
      setErr(true);
    }
  };
  const toggle = () => {
    const next = !open;
    setOpen(next);
    if (next && turns === null) void loadFrom(0);
  };
  // 펼쳐 둔 진행 중 대화에 새 턴이 들어오면(목록을 다시 받아 수가 늘면) 뒤쪽만 이어 받는다
  const have = turns?.length ?? 0;
  useEffect(() => {
    if (open && turns !== null && !more && have < note.n_turns) void loadFrom(have);
  }, [note.n_turns]); // eslint-disable-line react-hooks/exhaustive-deps
  const copy = async () => {
    // 받아 두지 않은 뒤쪽까지 모아 복사한다(노트는 1,000턴까지)
    let all = turns ?? [];
    try {
      while (all.length < note.n_turns) {
        const p = await api.voiceTurns(note.id, all.length, 500);
        if (!p.turns.length) break;
        all = [...all, ...p.turns];
        if (!p.more) break;
      }
    } catch {
      /* 받아 둔 만큼 */
    }
    if (await tryCopy(transcriptText(all), writeText)) toast("받아쓰기를 복사했습니다");
    else toast("복사하지 못했습니다");
  };
  const setRef = async (on: boolean) => {
    try {
      await api.voiceSetRef(note.id, on);
      toast(on ? "다음 요청에 참고로 붙입니다" : "다음 요청에 붙이지 않습니다");
    } catch {
      toast("바꾸지 못했습니다");
    }
    onChanged?.();
  };
  const remove = async () => {
    if (!window.confirm("이 음성 대화 받아쓰기를 이 PC 에서 지웁니다. 이미 요청에 붙여 보낸 글은 그 요청 기록에 남습니다. 지울까요?")) return;
    try {
      await api.voiceDelete([note.id]);
      toast("음성 대화를 지웠습니다");
    } catch {
      toast("지우지 못했습니다");
    }
    onChanged?.();
  };
  const chip = refChip(note);

  return (
    <div className={`voice-card ${note.done ? "" : "live"}`} data-voice={note.id}>
      <button className="voice-head" onClick={toggle} aria-expanded={open} title={open ? "접기" : "받아쓰기 펼치기"}>
        {open ? <ChevronDown size={14} /> : <ChevronRight size={14} />}
        <Mic size={14} aria-hidden />
        <span className="voice-title">음성 대화</span>
        <span className="voice-meta">{voiceMeta(note)}</span>
        <span className={`voice-chip ${chip.tone}`}>{chip.text}</span>
      </button>
      {!open && note.preview && <p className="voice-preview">{note.preview}</p>}
      {open && (
        <>
          {turns === null && !err && <p className="voice-preview">불러오는 중…</p>}
          {err && <p className="voice-preview">받아쓰기를 불러오지 못했습니다</p>}
          {turns && <VoiceTurns turns={turns} />}
          <div className="voice-actions">
            {more && (
              <button className="more" onClick={() => void loadFrom(turns?.length ?? 0)}>
                더 보기
              </button>
            )}
            <button className="more" onClick={() => void copy()}>
              <Copy size={12} /> 복사
            </button>
            {note.ref_state === "pending" && (
              <button className="more" onClick={() => void setRef(false)} title="이 음성 대화를 다음 요청에 붙이지 않습니다">
                붙이지 않기
              </button>
            )}
            {canAttach(note) && (
              <button className="more" onClick={() => void setRef(true)} title="이 PC 의 입력창이나 폰에서 이 세션에 보내는 다음 요청에 참고로 한 번 붙입니다(예약 전송 제외)">
                다음 요청에 붙이기
              </button>
            )}
            <button className="more danger" onClick={() => void remove()}>
              <Trash2 size={12} /> 지우기
            </button>
          </div>
        </>
      )}
    </div>
  );
}
