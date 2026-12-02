import { useEffect, useId, useRef, useState } from "react";
import { Handshake, TriangleAlert } from "lucide-react";
import { api, type DelegateJob } from "../api";
import { DELEGATE_TEXT as T, EFFORT_LABEL, SCOPE_LABEL, bytesText, directionText, policyLine } from "../delegate";
import { useTrapFocus } from "./RemoteSheet";
import { TopLayer } from "./TopLayer";

const WAIT_MIN = 30;

/**
 * 작업 위임 허용 창 — 한 세션(Claude Code 또는 Codex)이 MCP 도구로 다른 쪽 AI 에 맡긴 작업을 이 PC 에서 허용해야 실행한다(Rust `delegate_job`).
 * 방향 · 요청 세션(Codex 는 늘 미확인) · 종류 · 범위(쓰기는 더 강하게) · 작업 글 전문 · 자료 · 첨부 목록(펼쳐 보기) · 분담 정책 추천 · 실행 경로 · 과금 · 전송 고지를 보이고,
 * 과금 게이트·꺼 둠·하루 상한에 걸리면 [허용]을 막고 까닭을 보인다. Esc = 거부(안전한 쪽).
 */
export function DelegateRequestDialog({ jobs, toast, onChanged }: { jobs: DelegateJob[]; toast: (m: string) => void; onChanged: () => void }) {
  const pending = jobs.filter((j) => j.state === "pending");
  const held = jobs.filter((j) => j.notify === "held");
  const job = pending[0] ?? held[0];
  if (!job) return null;
  return <Card key={job.id} job={job} more={pending.length > 1 ? pending.length - 1 : 0} toast={toast} onChanged={onChanged} />;
}

export function Card({ job, more, toast, onChanged }: { job: DelegateJob; more: number; toast: (m: string) => void; onChanged: () => void }) {
  const [busy, setBusy] = useState(false);
  const [open, setOpen] = useState<string | null>(null);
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
  const decide = (approve: boolean) => run(() => api.delegateDecide(job.id, approve), approve ? T.allowed : T.denied);
  useTrapFocus(box, () => (isPending ? decide(false) : run(() => api.delegateDismiss(job.id))));
  const write = job.scope === "write";
  return (
    <TopLayer>
      <div className="modal-back urgent" role="presentation">
        <div ref={box} className={write ? "modal img-req dlg-req write" : "modal img-req dlg-req"} role="dialog" aria-modal="true" aria-labelledby={titleId} aria-describedby={descId}>
          <h3 id={titleId} className="img-req-head">
            <Handshake size={18} aria-hidden /> {isPending ? `${T.title} · ${directionText(job)}` : T.heldTitle}
          </h3>
          <div id={descId}>
            <p className="set-note">
              {T.from(job.session_name, directionText(job))}
              {!job.verified && <span className="rm-warn"> · {job.from === "codex" ? T.codexUnverified : T.unverified}</span>}
            </p>
            {isPending ? (
              <>
                {job.auto_note && (
                  <p className="set-note small auto-note">
                    <TriangleAlert size={13} aria-hidden /> {T.autoNote}: {job.auto_note}
                  </p>
                )}
                <p className={write ? "rm-danger-note" : "set-note small"}>
                  {write && <TriangleAlert size={14} aria-hidden />}
                  <span>
                    <strong>{SCOPE_LABEL[job.scope]}</strong> — {job.scope_note}
                  </span>
                </p>
                <pre className="img-req-prompt">{job.task}</pre>
                {job.context && (
                  <details className="dlg-more">
                    <summary>
                      {T.context} · {job.context.length.toLocaleString()}자
                    </summary>
                    <pre className="img-req-prompt">{job.context}</pre>
                  </details>
                )}
                {job.files.length > 0 && (
                  <ul className="img-req-files dlg-files" aria-label={T.files}>
                    {job.files.map((f) => (
                      <li key={f.path}>
                        <code>{f.path}</code> · {bytesText(f.bytes)}{" "}
                        <button className="btn small" onClick={() => setOpen(open === f.path ? null : f.path)}>
                          {T.showFile}
                        </button>
                        {open === f.path && <pre className="img-req-prompt">{f.text}</pre>}
                      </li>
                    ))}
                  </ul>
                )}
                {job.pii && (
                  <p className="rm-danger-note">
                    <TriangleAlert size={14} aria-hidden />
                    <span>{T.pii(job.pii)}</span>
                  </p>
                )}
                <dl className="kv">
                  <dt>{T.kind}</dt>
                  <dd>{job.kind_label}</dd>
                  <dt>{T.effort}</dt>
                  <dd>
                    {EFFORT_LABEL[job.effort] ?? job.effort} · {T.limit} {job.limit_min}분
                  </dd>
                  <dt>{T.policy}</dt>
                  <dd>{policyLine(job.policy, job.from)}</dd>
                  {job.pick_note && (
                    <>
                      <dt>{T.pick}</dt>
                      <dd>{job.pick_note}</dd>
                    </>
                  )}
                  <dt>{T.route}</dt>
                  <dd>{job.route}</dd>
                  <dt>{T.billing}</dt>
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
                <p className="set-note">{job.hold_note ?? T.heldNote}</p>
                <ul className="img-req-files">
                  {[job.result, ...job.out_files].filter(Boolean).map((f) => (
                    <li key={f as string}>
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
                <button className={write ? "btn danger" : "btn primary"} disabled={busy || !!job.gate} title={job.gate ?? undefined} onClick={() => decide(true)}>
                  {T.allow}
                </button>
                <button className="btn" disabled={busy} onClick={() => decide(false)}>
                  {T.deny}
                </button>
                <span className="set-note small rm-tight" aria-live="off">
                  {T.autoDeny(left)}
                  {more > 0 && ` · ${T.more(more)}`}
                </span>
              </>
            ) : (
              <>
                {job.resend_ok !== false && (
                  <button className="btn primary" disabled={busy} onClick={() => run(() => api.delegateResend(job.id))}>
                    {T.resend}
                  </button>
                )}
                <button className="btn" disabled={busy} onClick={() => run(() => api.delegateDismiss(job.id))}>
                  {T.dismiss}
                </button>
              </>
            )}
          </div>
        </div>
      </div>
    </TopLayer>
  );
}
