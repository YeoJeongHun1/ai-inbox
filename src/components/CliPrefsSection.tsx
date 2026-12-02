import { useEffect, useState } from "react";
import { api, type CliPrefsView } from "../api";

const MODE_LABEL: Record<string, string> = {
  default: "default(manual — 매번 확인)",
  acceptEdits: "acceptEdits(파일 수정은 자동)",
  plan: "plan(계획만)",
  auto: "auto",
  dontAsk: "dontAsk(허용 목록 밖은 거부)",
};

/** "CLI 설정 따르기"(기본 켬) — 앱이 Claude Code·Codex 를 대신 실행·이어 실행할 때 붙이는 옵션(src-tauri/src/cli_prefs.rs) */
export function CliPrefsSection({ toast }: { toast: (m: string) => void }) {
  const [view, setView] = useState<CliPrefsView | null>(null);
  const [claudeModel, setClaudeModel] = useState("");
  const [codexModel, setCodexModel] = useState("");

  const reload = () =>
    api
      .cliPrefsGet()
      .then((v) => {
        setView(v);
        setClaudeModel(v.prefs.claude_model ?? "");
        setCodexModel(v.prefs.codex_model ?? "");
      })
      .catch((e) => toast(String(e)));
  useEffect(() => {
    reload();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const setText = async (key: string, value: string) => {
    try {
      await api.cliPrefsSet(key, value);
    } catch (e) {
      toast(String(e));
    }
    reload();
  };
  const setFollow = async (on: boolean) => {
    try {
      await api.setSetting("cli_follow", on ? 1 : 0);
    } catch (e) {
      toast(String(e));
    }
    reload();
  };

  const p = view?.prefs;
  const seen = view?.seen;
  const show = (v: string | null | undefined) => v ?? "설정 없음(CLI 기본값)";
  return (
    <section className="set" data-set-id="cli">
      <h3>CLI 설정 따르기</h3>
      <label className="check" data-set-id="cli-follow">
        <input type="checkbox" checked={p?.follow ?? true} onChange={(e) => setFollow(e.target.checked)} />
        CLI 설정 따르기(기본 켬 · 끌 수 있음)
      </label>
      <p className="set-note small">
        켜면 앱이 Claude Code·Codex 를 대신 실행하거나 이어 실행할 때(입력창·폰에서 보낸 말로 꺼진 세션 이어 실행 · 새 작업 · 대화 압축/비우기) 권한 모드·모델·샌드박스
        옵션을 붙이지 않고 CLI 가 원래 읽는 설정(~/.claude/settings.json 의 permissions.defaultMode·model, 프로젝트 .claude/settings*.json, ~/.codex/config.toml)을 그대로
        씁니다. <strong>CLI 설정이 전부 허용(bypassPermissions)·auto 이거나 Codex 샌드박스가 danger-full-access 면 폰에서 보낸 말로 이어 실행할 때도 그 모드로 돕니다.</strong>{" "}
        좁게 두려면 아래에서 권한 모드·샌드박스를 덮어쓰거나 이 설정을 끄세요. 끄면 이전 방식대로 이어 실행의 권한 모드를 그 세션의 마지막 모드로(전부 허용·모름은 default),
        Codex 샌드박스를 그 스레드가 쓰던 값으로(전권은 workspace-write) 앱이 고정합니다.
      </p>
      <p className="set-note small" data-set-id="cli-seen">
        지금 CLI 설정(사용자 설정 파일): Claude Code 권한 모드 {show(seen?.claude_mode)} · 모델 {show(seen?.claude_model)} / Codex 모델 {show(seen?.codex_model)} · 샌드박스{" "}
        {show(seen?.codex_sandbox)}
      </p>
      <label className="select-row" data-set-id="cli-claude-mode">
        <span>Claude Code 권한 모드 덮어쓰기</span>
        <select value={p?.claude_mode ?? ""} onChange={(e) => setText("cli_claude_mode", e.target.value)}>
          <option value="">덮어쓰지 않음(CLI 설정)</option>
          {(view?.claude_modes ?? []).map((m) => (
            <option key={m} value={m}>
              {MODE_LABEL[m] ?? m}
            </option>
          ))}
        </select>
      </label>
      <label className="select-row" data-set-id="cli-claude-model">
        <span>Claude Code 모델 덮어쓰기</span>
        <input
          type="text"
          value={claudeModel}
          placeholder="비우면 CLI 설정(예: sonnet · opus · haiku)"
          spellCheck={false}
          onChange={(e) => setClaudeModel(e.target.value)}
          onBlur={() => claudeModel.trim() !== (p?.claude_model ?? "") && setText("cli_claude_model", claudeModel)}
          onKeyDown={(e) => e.key === "Enter" && (e.target as HTMLInputElement).blur()}
        />
      </label>
      <label className="select-row" data-set-id="cli-codex-sandbox">
        <span>Codex 샌드박스 덮어쓰기</span>
        <select value={p?.codex_sandbox ?? ""} onChange={(e) => setText("cli_codex_sandbox", e.target.value)}>
          <option value="">덮어쓰지 않음(CLI 설정)</option>
          {(view?.codex_sandboxes ?? []).map((m) => (
            <option key={m} value={m}>
              {m}
            </option>
          ))}
        </select>
      </label>
      <label className="select-row" data-set-id="cli-codex-model">
        <span>Codex 모델 덮어쓰기</span>
        <input
          type="text"
          value={codexModel}
          placeholder="비우면 CLI 설정"
          spellCheck={false}
          onChange={(e) => setCodexModel(e.target.value)}
          onBlur={() => codexModel.trim() !== (p?.codex_model ?? "") && setText("cli_codex_model", codexModel)}
          onKeyDown={(e) => e.key === "Enter" && (e.target as HTMLInputElement).blur()}
        />
      </label>
      <p className="set-note small">
        덮어쓰기는 따르기 설정과 상관없이 앞섭니다. 전부 허용(bypassPermissions)·danger-full-access 는 고를 수 없습니다 — 앱은 전권 옵션을 직접 붙이지 않습니다. Codex 이어 실행의
        승인 정책은 답할 사람이 없는 실행이라 늘 never 입니다. 내부 요약·이력 검색(도구 없음 · 세션 저장 안 함)과 작업 위임(읽기 전용 · 도구 없음) · 이미지 위임(격리 폴더)은 이
        설정과 상관없이 앱이 정한 옵션으로 돕니다. 터미널에서 직접 연 세션은 앱이 실행하지 않으므로 이 설정과 무관합니다.
      </p>
    </section>
  );
}
