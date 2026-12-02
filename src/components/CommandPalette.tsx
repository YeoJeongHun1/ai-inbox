import { useEffect, useMemo, useRef, useState, type KeyboardEvent as ReactKeyboardEvent } from "react";
import { Command, CornerDownLeft, FileText, MessageSquare, Search, Settings2 } from "lucide-react";
import { holdPaletteResult } from "../imeGuard";
import { listenPaletteEsc, preparePalette, searchPalette, stepActive, type PaletteHit, type PaletteItem, type PaletteResult, type Seg } from "../palette";
import { bodyItem, PALETTE_TEXT } from "../paletteItems";
import "../palette.css";
import { useImeGuard } from "../useImeGuard";

const ICON = { command: Command, session: MessageSquare, setting: Settings2, body: Search } as const;

function Marked({ segs }: { segs: Seg[] }) {
  return (
    <>
      {segs.map((s, i) => (s.hit ? <mark key={i}>{s.text}</mark> : <span key={i}>{s.text}</span>))}
    </>
  );
}

function Row({ h, i, on, onHover, onRun }: { h: PaletteHit; i: number; on: boolean; onHover: (i: number) => void; onRun: (it: PaletteItem) => void }) {
  const Icon = ICON[h.item.kind] ?? FileText;
  return (
    <li
      id={`pal-${i}`}
      role="option"
      aria-selected={on}
      className={`pal-row${on ? " on" : ""}`}
      onMouseMove={() => !on && onHover(i)}
      // 입력칸 초점을 지킨다(한글 조합 중 클릭이 늦게 와도 mouseup 에서 실행)
      onMouseDown={(e) => e.preventDefault()}
      onMouseUp={(e) => e.button === 0 && onRun(h.item)}
    >
      <Icon size={14} className="pal-ico" aria-hidden />
      <span className="pal-main">
        <span className="pal-title">
          <Marked segs={h.title} />
        </span>
        {h.sub.length > 0 && (
          <span className="pal-sub">
            <Marked segs={h.sub} />
          </span>
        )}
        {h.snippet && (
          <span className="pal-snippet">
            <Marked segs={h.snippet} />
          </span>
        )}
        {h.via.length > 0 && <span className="pal-via">관련어: {h.via.slice(0, 3).join(", ")}</span>}
      </span>
      {h.item.keys && <kbd className="pal-keys">{h.item.keys}</kbd>}
      {on && <CornerDownLeft size={13} className="pal-enter" aria-hidden />}
    </li>
  );
}

/**
 * ⌘K 명령 팔레트 — 명령·세션·설정을 한 칸에서 찾아 Enter 로 실행한다. 키보드만으로(↑↓ · Enter · Esc · ⌘K 다시 누르면 닫힘).
 * 거르기는 `palette.ts`(순수). 항목은 App 이 만들어 넘기고, 실행도 App 이 한다(`onRun`).
 */
export function CommandPalette({ items, onRun, onClose, initialQuery = "" }: { items: PaletteItem[]; onRun: (it: PaletteItem) => void; onClose: () => void; initialQuery?: string }) {
  const [q, setQ] = useState(initialQuery);
  const [active, setActive] = useState(0);
  const input = useRef<HTMLInputElement>(null);
  // 한글 조합을 확정하는 Enter 는 실행하지 않는다(macOS WebKit 은 composition 이벤트 없이 input insertReplacementText 뒤 keyCode 13 으로 보낸다 — imeGuard.ts)
  const ime = useImeGuard();
  const prepared = useMemo(() => preparePalette(items), [items]);
  const found = useMemo(() => searchPalette(prepared, q, bodyItem), [prepared, q]);
  // 조합 중간 글자('세셔')로 0개가 되면 직전 결과를 둔다 — 목록이 비었다 다시 차며 팔레트 높이가 깜빡이지 않게(확정 뒤 0개는 그대로)
  // 조합 중은 composition 이벤트 또는 '조합 중으로 추정'(마지막 keydown 229 · WebKit) — useImeGuard
  const shown = useRef<PaletteResult | null>(null);
  const result = holdPaletteResult(shown.current, found, ime.composing);
  shown.current = result;
  const flat = result.flat;
  const cur = Math.min(active, Math.max(0, flat.length - 1));

  useEffect(() => {
    input.current?.focus();
    // ⌘K 를 다시 누르면 닫는다(팔레트가 열린 동안 빠른 전환 키는 모달이라 받지 않는다)
    const onKey = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && !e.altKey && !e.shiftKey && (e.code === "KeyK" || e.key.toLowerCase() === "k")) {
        e.preventDefault();
        onClose();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  // 입력칸 초점이 빠져도(안내 줄 클릭·Tab) Esc 로 닫는다 — 입력칸에서 난 Esc 는 아래 onKeyDown 이 지금처럼 받는다(palette.ts listenPaletteEsc)
  const composingRef = useRef(ime.composing);
  composingRef.current = ime.composing;
  useEffect(
    () => listenPaletteEsc(document, { isInput: (t) => t === input.current, composing: () => composingRef.current, onClose }),
    [onClose],
  );

  useEffect(() => {
    document.getElementById(`pal-${cur}`)?.scrollIntoView({ block: "nearest" });
  }, [cur]);

  const run = (it: PaletteItem | undefined) => {
    if (!it) return;
    onClose();
    onRun(it);
  };

  const onKeyDown = (e: ReactKeyboardEvent<HTMLInputElement>) => {
    if (ime.swallowEnter(e)) return;
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      setActive(stepActive(cur, flat.length, e.key === "ArrowDown" ? 1 : -1));
    } else if (e.key === "Enter") {
      e.preventDefault();
      run(flat[cur]?.item);
    } else if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      onClose();
    } else if (e.key === "Home" && e.altKey) {
      setActive(0);
    }
  };

  let i = 0;
  return (
    <div className="modal-back pal-back" role="dialog" aria-modal="true" aria-label={PALETTE_TEXT.title} onMouseDown={(e) => e.target === e.currentTarget && onClose()}>
      {/* 팔레트 안 빈 곳·안내 줄을 눌러도 입력칸 초점을 지킨다(입력칸 자체를 누를 때만 기본 동작 — 커서 옮기기) */}
      <div className="pal" onMouseDown={(e) => e.target !== input.current && e.preventDefault()}>
        <div className="pal-head">
          <Search size={16} aria-hidden />
          <input
            ref={input}
            className="pal-input"
            type="text"
            placeholder={PALETTE_TEXT.placeholder}
            aria-label={PALETTE_TEXT.placeholder}
            aria-controls="pal-list"
            aria-activedescendant={flat.length ? `pal-${cur}` : undefined}
            value={q}
            onChange={(e) => {
              setQ(e.target.value);
              setActive(0);
            }}
            onKeyDown={onKeyDown}
            {...ime.bind}
            spellCheck={false}
            autoComplete="off"
          />
          <span className="pal-count" aria-live="polite">
            {PALETTE_TEXT.count(result.total)}
          </span>
        </div>
        <ul id="pal-list" className="pal-list" role="listbox" aria-label={PALETTE_TEXT.title}>
          {result.total === 0 && q.trim() && <li className="pal-empty">{PALETTE_TEXT.empty}</li>}
          {result.groups.map((g) => (
            <li key={g.kind} className="pal-group" role="presentation">
              <div className="pal-group-h" role="presentation">
                {PALETTE_TEXT.groups[g.kind]}
                {g.kind !== "body" && <span className="pal-group-n">{g.total}</span>}
              </div>
              <ul role="group" aria-label={PALETTE_TEXT.groups[g.kind]}>
                {g.hits.map((h) => {
                  const n = i++;
                  return <Row key={h.item.key} h={h} i={n} on={n === cur} onHover={setActive} onRun={(it) => run(it)} />;
                })}
                {g.total > g.hits.length && <li className="pal-more">{PALETTE_TEXT.more(g.total - g.hits.length)}</li>}
              </ul>
            </li>
          ))}
        </ul>
        <p className="pal-hint">{PALETTE_TEXT.hint}</p>
      </div>
    </div>
  );
}
