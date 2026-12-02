import { Component, type ErrorInfo, type ReactNode } from "react";
import { RotateCcw, TriangleAlert, X } from "lucide-react";
import { DRAG_HINT } from "../keys";

/**
 * 화면 일부의 렌더 오류를 그 자리에서 막는다 — 카드 하나·대화 하나가 예외를 내도 창 전체가 하얗게 되지 않게.
 * 렌더 중 예외만 잡는다(이벤트 처리기·비동기 실패는 React 가 경계로 보내지 않는다 — 그쪽은 각자 toast).
 * 수집·폰 연결·예약 전송은 Rust 쪽 스레드라 화면 오류와 무관하게 계속 돈다.
 */
export type BoundaryKind = "screen" | "pane" | "chat" | "doc" | "card" | "modal";

export const BOUNDARY_TEXT: Record<BoundaryKind, { title: string; body: string }> = {
  screen: {
    title: "화면을 그리다 오류가 났습니다",
    body: "화면만 멈췄고 대화 모으기·폰 연결·예약 전송은 그대로 돕니다. [다시 시도]로 화면을 다시 그리고, 되풀이되면 앱을 다시 시작하세요.",
  },
  pane: { title: "세션 목록을 그리지 못했습니다", body: "[다시 시도]로 목록을 다시 그립니다." },
  chat: { title: "이 대화를 그리지 못했습니다", body: "다른 세션은 그대로 열 수 있습니다. [다시 시도]로 이 대화를 다시 그립니다." },
  doc: { title: "문서를 그리지 못했습니다", body: "[다시 시도]로 다시 그리거나 문서를 닫으세요." },
  card: { title: "이 요청을 그리지 못했습니다", body: "내용이 바뀌면 저절로 다시 그립니다." },
  modal: { title: "이 창을 그리지 못했습니다", body: "[다시 시도]로 다시 그리거나 창을 닫으세요." },
};

/** 화면에 보일 오류 한 줄(길면 자른다) — 자세히 펼침에만 */
export function errorLine(e: unknown): string {
  const s = e instanceof Error ? `${e.name}: ${e.message}` : String(e);
  return s.length > 300 ? `${s.slice(0, 300)}…` : s;
}

/** 오류를 풀고 다시 그릴 때인가 — 오류가 이미 있던 상태에서 열쇠가 바뀌었을 때만.
 *  오류를 낸 바로 그 갱신에서 열쇠도 바뀌었으면 풀지 않는다(풀면 같은 오류를 곧바로 다시 낸다). */
export function shouldReset(prevKey: unknown, nextKey: unknown, prevError: boolean, error: boolean): boolean {
  return error && prevError && !Object.is(prevKey, nextKey);
}

interface Props {
  /** 어디서 났는지 — 개발 도구 콘솔 기록에만(화면에 안 나온다) */
  where: string;
  kind: BoundaryKind;
  /** 바뀌면 오류를 풀고 다시 그린다(다른 세션·요청으로 옮겼을 때 · 그 요청 내용이 바뀌었을 때) */
  resetKey?: unknown;
  /** 문서·창 꼴 — [닫기]. 창 꼴인데 없으면(허용 창처럼 열고 닫음을 부모가 정하지 않는 창) [닫기]가
   *  오류 자리만 접는다 — 열쇠가 바뀌면(새 요청이 오면) 다시 그려 본다 */
  onClose?: () => void;
  children?: ReactNode;
}

interface State {
  error: unknown;
  failed: boolean;
  /** 오류 자리를 접었나(창 꼴 · onClose 없음) */
  hidden: boolean;
}

export class ErrorBoundary extends Component<Props, State> {
  state: State = { error: null, failed: false, hidden: false };

  static getDerivedStateFromError(error: unknown): Partial<State> {
    return { error, failed: true };
  }

  componentDidCatch(error: unknown, info: ErrorInfo) {
    // 앱에 따로 쌓는 프론트 기록이 없다 — 개발 도구 콘솔에만(배포판은 열 수 없어 사용자에게 보이지 않는다)
    console.error(`[화면 오류] ${this.props.where}`, error, info.componentStack);
  }

  componentDidUpdate(prev: Props, prevState: State) {
    if (shouldReset(prev.resetKey, this.props.resetKey, prevState.failed, this.state.failed)) this.retry();
  }

  retry = () => this.setState({ error: null, failed: false, hidden: false });

  /** 창 꼴의 [닫기] — 부모가 닫는 함수를 주면 그것을, 아니면 오류 자리만 접는다 */
  close = () => (this.props.onClose ? this.props.onClose() : this.setState({ hidden: true }));

  render() {
    if (!this.state.failed) return this.props.children;
    if (this.state.hidden) return null;
    const closable = this.props.kind === "modal" || !!this.props.onClose;
    return <ErrorFallback kind={this.props.kind} error={this.state.error} onRetry={this.retry} onClose={closable ? this.close : undefined} />;
  }
}

/** 오류 자리 표시 — 그 칸의 틀(사이드바·대화·문서·창)을 지켜 배치가 무너지지 않게 */
export function ErrorFallback({ kind, error, onRetry, onClose }: { kind: BoundaryKind; error: unknown; onRetry: () => void; onClose?: () => void }) {
  const t = BOUNDARY_TEXT[kind];
  const body = (
    <div className={`eb-body eb-${kind}`} role="alert">
      {/* 창 꼴은 제목이 창 머리에 있다 */}
      {kind !== "modal" && (
        <p className="eb-title">
          <TriangleAlert size={kind === "card" ? 14 : 18} aria-hidden /> {t.title}
        </p>
      )}
      <p className="eb-note">{t.body}</p>
      <div className="eb-actions">
        <button className="btn" onClick={onRetry}>
          <RotateCcw size={14} /> 다시 시도
        </button>
        {onClose && (
          <button className="btn" onClick={onClose}>
            닫기
          </button>
        )}
      </div>
      <details className="eb-detail">
        <summary>자세히</summary>
        <code>{errorLine(error)}</code>
      </details>
    </div>
  );
  switch (kind) {
    case "screen":
      return (
        <div className="eb-screen">
          <header className="drag-bar eb-drag" data-tauri-drag-region="deep" title={DRAG_HINT} />
          {body}
        </div>
      );
    case "pane":
      return (
        <aside className="sidebar eb-pane">
          <header className="side-head drag-bar" data-tauri-drag-region="deep" title={DRAG_HINT}>
            <span className="wordmark">Conoti AI</span>
          </header>
          {body}
        </aside>
      );
    case "chat":
      return (
        <section className="chat eb-pane">
          <header className="chat-head drag-bar" data-tauri-drag-region="deep" title={DRAG_HINT} />
          {body}
        </section>
      );
    case "doc":
      return (
        <aside className="doc eb-pane">
          <header className="doc-head drag-bar" data-tauri-drag-region="deep" title={DRAG_HINT} />
          {body}
        </aside>
      );
    case "modal":
      return (
        <div className="modal-back" role="dialog" aria-modal="true" data-tauri-drag-region="false">
          <div className="modal eb-modal">
            <header className="modal-head">
              <h2>{t.title}</h2>
              {onClose && (
                <button className="icon-btn" onClick={onClose} title="닫기">
                  <X size={18} />
                </button>
              )}
            </header>
            {body}
          </div>
        </div>
      );
    case "card":
      return body;
  }
}
