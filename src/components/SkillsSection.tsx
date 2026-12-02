import { useEffect, useState } from "react";
import { api, type SkillCard } from "../api";
import { MANAGED_NOTE, applyButton, canRemove, cardBadge, opToast, stateText } from "../skillPack";

/**
 * 설정 › 스킬(탭) — 카드마다 설명 · 쓰는 앱 기능 · SKILL.md 내용 · 도구별 설치 상태와 [적용하기]·[제거].
 * 넣고 빼기는 Rust `skill_pack.rs`(표식 · 고친 사본 백업 · 같은 이름 남의 폴더 불간섭). 이미 있는 두 스킬은 상태·내용만 보인다.
 */
export function SkillsSection({ toast }: { toast: (m: string) => void }) {
  const [cards, setCards] = useState<SkillCard[] | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const load = () => {
    api
      .skillPackList()
      .then(setCards)
      .catch((e) => setErr(String(e)));
  };
  useEffect(load, []);

  const run = async (c: SkillCard, kind: "apply" | "remove") => {
    setBusy(c.name);
    setErr(null);
    try {
      const r = kind === "apply" ? await api.skillPackApply(c.name) : await api.skillPackRemove(c.name);
      setCards(r.cards);
      toast(opToast(c.title, kind, r.result));
    } catch (e) {
      setErr(String(e));
      load();
    } finally {
      setBusy(null);
    }
  };

  return (
    <section className="set">
      <h3>스킬 묶음 (SKILL.md)</h3>
      {/* 쓰기 범위 고지 — 접지 않는다(Note.tsx 원칙) */}
      <p className="set-note">
        세션의 AI 가 Conoti AI 의 기능(답 카드 · 폰 알림 · 예약 전송 · 이력 찾기 · 음성 받아쓰기)을 잘 쓰게 돕는 작업 안내서입니다. [적용하기]를 누르면 이 PC 에 있는
        도구에 <code>SKILL.md</code> 하나를 넣습니다(<code>~/.claude/skills/&lt;이름&gt;</code> · <code>~/.codex/skills/&lt;이름&gt;</code>) — 새로 여는 세션부터
        보입니다. 이 스킬들은 도구 권한을 넓히지 않고(허용 도구 목록 없음), <code>settings.json</code> 도 고치지 않습니다.
      </p>
      <p className="set-note small" data-set-id="skills-backup">
        앱이 넣은 폴더에는 표식 파일(<code>.conoti-ai-skill</code>)을 둡니다. 같은 이름의 다른 스킬 폴더와 다른 이름의 스킬은 건드리지 않습니다. 넣은 뒤 고친
        <code> SKILL.md</code> 는 다시 적용하거나 제거하기 전에 앱 데이터 폴더의 <code>skill-backups</code> 에 사본을 남깁니다(자동으로 지우지 않음). 앱이 새 판의 스킬을
        가지고 오면 켜질 때 넣어 둔 사본만 바꿉니다(고친 사본은 그대로).
      </p>
      {cards === null && !err && <p className="set-note small">확인 중…</p>}
      {cards && (
        <ul className="skill-list" data-set-id="skills-list">
          {cards.map((c) => (
            <SkillCardView key={c.name} card={c} busy={busy} onApply={() => run(c, "apply")} onRemove={() => run(c, "remove")} />
          ))}
        </ul>
      )}
      {err && <p className="set-err">{err}</p>}
    </section>
  );
}

export function SkillCardView({ card: c, busy, onApply, onRemove }: { card: SkillCard; busy: string | null; onApply: () => void; onRemove: () => void }) {
  const badge = cardBadge(c);
  const apply = applyButton(c);
  const pack = c.managed === "pack";
  const any = busy !== null;
  return (
    <li className={pack ? "skill-card" : "skill-card managed"}>
      <div className="skill-top">
        <div className="skill-name">
          <strong>{c.title}</strong>
          <code>{c.name}</code>
        </div>
        <span className={`skill-badge ${badge.tone}`}>{badge.text}</span>
      </div>
      <p className="skill-sum">{c.summary}</p>
      <dl className="kv skill-kv">
        <dt>쓰는 기능</dt>
        <dd>{c.uses.join(" · ")}</dd>
        <dt>이득</dt>
        <dd>{c.gain}</dd>
        <dt>한계</dt>
        <dd>{c.caution}</dd>
        <dt>Claude Code</dt>
        <dd className={c.claude === "installed" ? "ok" : undefined} title={c.claude_dir ?? undefined}>
          {stateText(c.claude)}
        </dd>
        <dt>Codex</dt>
        <dd className={c.codex === "installed" ? "ok" : undefined} title={c.codex_dir ?? undefined}>
          {stateText(c.codex)}
        </dd>
      </dl>
      <details className="skill-md">
        <summary>SKILL.md 내용 보기 (판 {c.version})</summary>
        <pre>{c.body}</pre>
      </details>
      {pack ? (
        <div className="set-row skill-actions">
          <button className="btn primary" disabled={any || !apply.enabled} onClick={onApply}>
            {busy === c.name ? "처리 중…" : apply.label}
          </button>
          <button className="btn" disabled={any || !canRemove(c)} onClick={onRemove}>
            제거
          </button>
        </div>
      ) : (
        <p className="set-note small">{MANAGED_NOTE[c.managed] ?? ""}</p>
      )}
    </li>
  );
}
