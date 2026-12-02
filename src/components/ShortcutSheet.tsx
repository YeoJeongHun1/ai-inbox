import { useEffect, useMemo, useRef, useState } from "react";
import { Keyboard, X } from "lucide-react";
import { kbd } from "../keys";
import { GROUP_ORDER, SHORTCUTS, filterShortcuts } from "../shortcuts";
import { KEYS_TEXT } from "../uiText";
import "../hub.css";

/** `?` 단축키 도움말 — 앱에 걸린 단축키 전부(묶음별) · 찾기. Esc·바깥 누르기로 닫는다 */
export function ShortcutSheet({ onClose }: { onClose: () => void }) {
  const [q, setQ] = useState("");
  const input = useRef<HTMLInputElement>(null);
  useEffect(() => {
    input.current?.focus();
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        onClose();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);
  const rows = useMemo(() => filterShortcuts(SHORTCUTS, q, kbd), [q]);
  return (
    <div className="modal-back" role="dialog" aria-modal="true" aria-label={KEYS_TEXT.title} onClick={(e) => e.target === e.currentTarget && onClose()}>
      <div className="modal keys-sheet">
        <header className="modal-head">
          <h2>
            <Keyboard size={17} /> {KEYS_TEXT.title}
          </h2>
          <button className="icon-btn" title={KEYS_TEXT.close} onClick={onClose}>
            <X size={18} />
          </button>
        </header>
        <input ref={input} className="keys-search" type="search" placeholder={KEYS_TEXT.search} aria-label={KEYS_TEXT.search} value={q} onChange={(e) => setQ(e.target.value)} spellCheck={false} />
        <div className="keys-body">
          {rows.length === 0 && <p className="keys-empty">{KEYS_TEXT.empty}</p>}
          {GROUP_ORDER.map((g) => {
            const list = rows.filter((r) => r.group === g);
            if (!list.length) return null;
            return (
              <section key={g} className="keys-group">
                <h3>{KEYS_TEXT.groups[g]}</h3>
                <dl>
                  {list.map((r) => (
                    <div className="keys-row" key={`${g}-${r.keys.join("")}-${r.desc}`}>
                      <dt>
                        {r.keys.map((k, i) => (k === "…" ? <span key={i} className="keys-sep">~</span> : <kbd key={i}>{kbd(k)}</kbd>))}
                      </dt>
                      <dd>{r.desc}</dd>
                    </div>
                  ))}
                </dl>
              </section>
            );
          })}
        </div>
        <p className="keys-hint">{KEYS_TEXT.hint}</p>
      </div>
    </div>
  );
}
