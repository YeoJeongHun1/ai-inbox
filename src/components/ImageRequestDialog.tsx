import { useEffect, useId, useRef, useState } from "react";
import { ImageIcon, TriangleAlert } from "lucide-react";
import { api, type ImageJob } from "../api";
import { useTrapFocus } from "./RemoteSheet";
import { TopLayer } from "./TopLayer";

export const IMAGE_TEXT = {
  title: "이미지 생성 요청",
  from: (name: string) => `${name} 세션이 이미지를 부탁했습니다`,
  unverified: "세션을 프로세스로 확인하지 못했습니다(PID 로만 찾음)",
  size: "크기",
  name: "파일 이름",
  route: "실행",
  billing: "과금",
  allow: "허용 — 만들기",
  deny: "거부",
  more: (n: number) => `대기 중인 요청 ${n}건 더`,
  allowed: "허용했습니다 — 만들면 그 세션에 결과를 돌려줍니다",
  denied: "거부했습니다 — 그 세션에 알립니다",
  heldTitle: "이미지 결과를 세션에 전하지 못했습니다",
  heldNote: "세션이 꺼져 있었거나 받을 수 없었습니다. 세션을 다시 연 뒤 [다시 보내기]를 누르거나, 파일을 직접 쓰세요.",
  resend: "다시 보내기",
  dismiss: "닫기",
  autoDeny: (min: number) => `${min}분 안에 답이 없으면 취소됩니다`,
  /** 항상 허용이 켜져 있는데 허용 창으로 온 요청의 까닭 머리 */
  autoNote: "항상 허용",
} as const;

const WAIT_MIN = 30;

/**
 * 이미지 위임 허용 창 — Claude 세션이 MCP 도구로 부탁한 이미지를 이 PC 에서 허용해야 Codex 로 만든다(Rust `image_job`).
 * 요청 글 전문 · 크기 · 실행 경로 · 과금 줄을 보이고, 과금 게이트(ChatGPT 구독 로그인만)에 걸리면 [허용]을 막고 까닭을 보인다.
 * Esc = 거부(안전한 쪽). 대기 요청이 없고 세션에 전하지 못한 결과가 있으면 그것을 보인다([다시 보내기]·[닫기]).
 */
export function ImageRequestDialog({ jobs, toast, onChanged }: { jobs: ImageJob[]; toast: (m: string) => void; onChanged: () => void }) {
  const pending = jobs.filter((j) => j.state === "pending");
  const held = jobs.filter((j) => j.notify === "held");
  const job = pending[0] ?? held[0];
  if (!job) return null;
  return <Card key={job.id} job={job} more={pending.length > 1 ? pending.length - 1 : 0} toast={toast} onChanged={onChanged} />;
}

function Card({ job, more, toast, onChanged }: { job: ImageJob; more: number; toast: (m: string) => void; onChanged: () => void }) {
  const [busy, setBusy] = useState(false);
  const box = useRef<HTMLDivElement>(null);
  const titleId = useId();
  const descId = useId();
  const isPending = job.state === "pending";
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const t = window.setInterval(() => setNow(Date.now()), 30_000);
    return () => window.clearInterval(t);
  }, []);
  const left = Math.max(0, Math.ceil((job.created_ms + WAIT_MIN * 60_000 - now) / 60_000));

  const run = async (f: () => Promise<void>, ok?: string) => {
    if (busy) return;
    setBusy(true);
    try {
      await f();
      if (ok) toast(ok);
    } catch (e) {
      toast(String(e));
    }
    setBusy(false);
    onChanged();
  };
  const decide = (approve: boolean) => run(() => api.imageDecide(job.id, approve), approve ? IMAGE_TEXT.allowed : IMAGE_TEXT.denied);
  useTrapFocus(box, () => (isPending ? decide(false) : run(() => api.imageDismiss(job.id))));

  return (
    <TopLayer>
      <div className="modal-back urgent" role="presentation">
        <div ref={box} className="modal img-req" role="dialog" aria-modal="true" aria-labelledby={titleId} aria-describedby={descId}>
          <h3 id={titleId} className="img-req-head">
            <ImageIcon size={18} aria-hidden /> {isPending ? IMAGE_TEXT.title : IMAGE_TEXT.heldTitle}
          </h3>
          <div id={descId}>
            <p className="set-note">
              {IMAGE_TEXT.from(job.session_name)}
              {!job.verified && <span className="rm-warn"> · {IMAGE_TEXT.unverified}</span>}
            </p>
            {isPending ? (
              <>
                {job.auto_note && (
                  <p className="set-note small auto-note">
                    <TriangleAlert size={13} aria-hidden /> {IMAGE_TEXT.autoNote}: {job.auto_note}
                  </p>
                )}
                <pre className="img-req-prompt">{job.prompt}</pre>
                <dl className="kv">
                  <dt>{IMAGE_TEXT.size}</dt>
                  <dd>{job.size}</dd>
                  <dt>{IMAGE_TEXT.name}</dt>
                  <dd>
                    <code>{job.out_name}</code>
                  </dd>
                  <dt>{IMAGE_TEXT.route}</dt>
                  <dd>{job.route}</dd>
                  <dt>{IMAGE_TEXT.billing}</dt>
                  <dd>{job.billing}</dd>
                </dl>
                <p className="set-note small">{job.privacy}</p>
                {job.gate && (
                  <p className="rm-danger-note">
                    <TriangleAlert size={14} aria-hidden />
                    <span>{job.gate}</span>
                  </p>
                )}
              </>
            ) : (
              <>
                <p className="set-note">{IMAGE_TEXT.heldNote}</p>
                <ul className="img-req-files">
                  {job.files.map((f) => (
                    <li key={f}>
                      <code>{f}</code>
                    </li>
                  ))}
                </ul>
                {job.error && <p className="set-note small">{job.error}</p>}
              </>
            )}
          </div>
          <div className="rm-actions rm-actions-start">
            {isPending ? (
              <>
                <button className="btn primary" disabled={busy || !!job.gate} title={job.gate ?? undefined} onClick={() => decide(true)}>
                  {IMAGE_TEXT.allow}
                </button>
                <button className="btn" disabled={busy} onClick={() => decide(false)}>
                  {IMAGE_TEXT.deny}
                </button>
                <span className="set-note small rm-tight" aria-live="off">
                  {IMAGE_TEXT.autoDeny(left)}
                  {more > 0 && ` · ${IMAGE_TEXT.more(more)}`}
                </span>
              </>
            ) : (
              <>
                <button className="btn primary" disabled={busy} onClick={() => run(() => api.imageResend(job.id))}>
                  {IMAGE_TEXT.resend}
                </button>
                <button className="btn" disabled={busy} onClick={() => run(() => api.imageDismiss(job.id))}>
                  {IMAGE_TEXT.dismiss}
                </button>
              </>
            )}
          </div>
        </div>
      </div>
    </TopLayer>
  );
}
