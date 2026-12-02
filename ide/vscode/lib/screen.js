'use strict';
// 터미널 화면 사본 — 셸 통합이 넘겨 주는 명령 출력(제어 글 포함 · `TerminalShellExecution.read()`)을 VS Code 터미널과 같은 엔진
// (xterm.js headless · 유니코드 11 글자 폭)에 그대로 먹여 지금 화면의 글을 다시 만든다. 앱은 이 글로 입력 칸·확인 창·모드 이름표를 읽는다
// (tmux `capture-pane` 과 같은 판정 — `session_live::parse`). 글자 색 등 꾸밈은 싣지 않는다.

const { Terminal } = require('../vendor/xterm-headless.js');
const { Unicode11Addon } = require('../vendor/addon-unicode11.js');

const MAX_COLS = 1000;
const MAX_ROWS = 500;

function sizeOk(s) {
  return !!s && Number.isInteger(s.cols) && Number.isInteger(s.rows) && s.cols >= 2 && s.rows >= 2 && s.cols <= MAX_COLS && s.rows <= MAX_ROWS;
}

class Screen {
  /** @param {{cols:number, rows:number}} size @param {{unicode?: string, scrollback?: number}} [opt] */
  constructor(size, opt = {}) {
    if (!sizeOk(size)) throw new Error('bad size');
    this.term = new Terminal({ cols: size.cols, rows: size.rows, scrollback: opt.scrollback ?? 500, allowProposedApi: true });
    if (opt.unicode !== '6') {
      this.term.loadAddon(new Unicode11Addon());
      this.term.unicode.activeVersion = '11';
    }
    this.flushed = Promise.resolve();
    this.disposed = false;
  }

  get cols() {
    return this.term.cols;
  }

  get rows() {
    return this.term.rows;
  }

  /** 실제 터미널 크기가 바뀌었으면 맞춘다(그 뒤에 온 출력부터 새 크기 — 실제 터미널과 같은 순서) */
  fit(size) {
    if (this.disposed || !sizeOk(size)) return;
    if (size.cols !== this.term.cols || size.rows !== this.term.rows) this.term.resize(size.cols, size.rows);
  }

  write(data) {
    if (this.disposed || typeof data !== 'string' || !data) return;
    this.flushed = new Promise((resolve) => this.term.write(data, resolve));
  }

  /** 지금 화면(맨 아래 rows 줄 — `history` 를 주면 그 위로 밀려 올라간 줄도 그만큼) — 줄 끝 공백은 뗀다. 먹인 출력이 다 그려진 뒤의 화면 */
  async text(history = 0) {
    await this.flushed;
    if (this.disposed) return null;
    const b = this.term.buffer.active;
    const out = [];
    const top = Math.max(0, b.baseY - (Number.isInteger(history) && history > 0 ? Math.min(history, 2000) : 0));
    for (let i = top; i < b.baseY + this.term.rows; i++) {
      const line = b.getLine(i);
      // 쳐 넣은 공백도 줄 끝이면 뗀다(tmux capture-pane 과 같은 꼴)
      out.push(line ? line.translateToString(true).replace(/[ \t]+$/, '') : '');
    }
    return out.join('\n');
  }

  dispose() {
    if (this.disposed) return;
    this.disposed = true;
    this.term.dispose();
  }
}

module.exports = { Screen, sizeOk };
