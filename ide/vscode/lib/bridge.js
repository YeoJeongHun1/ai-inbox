'use strict';
// Conoti AI 앱 ↔ 이 IDE 창의 통합 터미널 — 얇은 통로(규격 docs/IDE-BRIDGE.md · 보안 SECURITY.md "IDE 확장 연결").
//
// - 앱 데이터 폴더가 있을 때만(앱이 설치돼 있을 때) `<데이터 폴더>/ide-bridge/` 에 이 창의 알림 파일(`<앱>-<pid>.json`, 600)을 쓰고
//   본인 전용 유닉스 소켓을 연다. 네트워크 포트는 열지 않는다. 요청마다 알림 파일의 토큰(무작위 32바이트)을 맞춰 본다.
// - 하는 일은 넷뿐이다: 어느 터미널이 그 PID 의 조상 셸인가(`find`) · 그 터미널의 지금 화면 글(`screen`) · 글자 그대로 넣기(`text` — 제어 글자 없음)
//   · 정해진 키 하나(`key` — Enter · Shift+Tab · Ctrl+S · Backspace · Escape). 언제 무엇을 넣을지(쉬는지 · 확인 창 · 쓰던 글 · 모드)는 앱이 정한다.
// - 화면은 셸 통합의 명령 출력(`onDidStartTerminalShellExecution` → `execution.read()`)으로만 다시 만든다 — 확장이 켜진 뒤 시작한 명령만 보인다.
//   넣기(`text`·`key`)도 화면을 읽고 있는(명령이 도는) 터미널에만 — 빈 셸 프롬프트에는 넣지 않는다.
// - 터미널 글·토큰은 로그에 남기지 않는다.

const net = require('net');
const fs = require('fs');
const path = require('path');
const os = require('os');
const crypto = require('crypto');

const { keyBytes, textOk } = require('./keys');
const { Screen } = require('./screen');
const ttyLib = require('./tty');

const PROTO = 1;
const APP_ID = 'com.yeojeonghun.ai-inbox';
const DIR_NAME = 'ide-bridge';
const LINE_MAX = 64 * 1024;
const IDLE_MS = 15000;
const PIDS_MAX = 64;
const EXT_VERSION = require('../package.json').version;

/** 앱 데이터 폴더(앱 `paths::data_dir` 와 같은 규칙) — 시험·진단은 `AI_INBOX_DATA_DIR` */
function dataDir(env = process.env, platform = process.platform, home = os.homedir()) {
  const o = env.AI_INBOX_DATA_DIR;
  if (typeof o === 'string' && o.trim()) return o;
  if (platform === 'darwin') return path.join(home, 'Library', 'Application Support', APP_ID);
  if (platform === 'win32') return path.join(env.LOCALAPPDATA || path.join(home, 'AppData', 'Local'), APP_ID);
  return path.join(env.XDG_DATA_HOME || path.join(home, '.local', 'share'), APP_ID);
}

function pidAlive(pid) {
  if (!Number.isInteger(pid) || pid <= 0) return false;
  try {
    process.kill(pid, 0);
    return true;
  } catch (e) {
    return e && e.code === 'EPERM';
  }
}

/** 소켓 경로 — 유닉스 소켓 경로 길이 한도(macOS 104바이트)를 넘으면 사용자 임시 폴더(macOS 는 본인 전용)로 */
function sockPathFor(dir, tag, platform = process.platform, tmp = os.tmpdir()) {
  if (platform === 'win32') return `\\\\.\\pipe\\conoti-ide-${tag}-${crypto.randomBytes(6).toString('hex')}`;
  const p = path.join(dir, `${tag}.sock`);
  return Buffer.byteLength(p) <= 100 ? p : path.join(tmp, `conoti-ide-${tag}.sock`);
}

function tokenEq(a, b) {
  if (typeof a !== 'string' || typeof b !== 'string' || a.length !== b.length) return false;
  return crypto.timingSafeEqual(Buffer.from(a), Buffer.from(b));
}

function withTimeout(p, ms, fallback) {
  return new Promise((resolve) => {
    const t = setTimeout(() => resolve(fallback), ms);
    Promise.resolve(p).then(
      (v) => {
        clearTimeout(t);
        resolve(v);
      },
      () => {
        clearTimeout(t);
        resolve(fallback);
      },
    );
  });
}

function slug(s) {
  return (
    String(s || 'ide')
      .toLowerCase()
      .replace(/[^a-z0-9-]/g, '')
      .slice(0, 24) || 'ide'
  );
}

class Bridge {
  /**
   * @param {object} o
   * @param {any} o.vscode — `vscode` 모듈(시험은 가짜)
   * @param {string} o.base — 앱 데이터 폴더
   * @param {(m: string) => void} [o.log]
   * @param {(t: any) => Promise<{size(): {cols:number,rows:number}|null, close(): void}|null>} [o.sizer]
   * @param {number} [o.pollMs] — 앱 데이터 폴더가 생겼나·알림 파일이 그대로인가 다시 보는 간격
   */
  constructor({ vscode, base, log = () => {}, sizer = ttyLib.sizerOf, pollMs = 30000 }) {
    this.vscode = vscode;
    this.base = base;
    this.dir = path.join(base, DIR_NAME);
    this.log = log;
    this.sizer = sizer;
    this.pollMs = pollMs;
    this.token = crypto.randomBytes(32).toString('hex');
    this.app = slug(vscode.env && vscode.env.uriScheme);
    this.tag = `${this.app}-${process.pid}`;
    this.file = path.join(this.dir, `${this.tag}.json`);
    this.sock = null;
    this.server = null;
    this.recs = new Map(); // 터미널 → 기록
    this.byId = new Map(); // id → 기록
    this.seq = 0;
    this.subs = [];
    this.timer = null;
    this.stopped = false;
    this.registering = null;
  }

  // ── 터미널 따라가기 ───────────────────────────────────────────────────────

  rec(t) {
    let r = this.recs.get(t);
    if (!r) {
      r = { id: `t${++this.seq}`, t, exec: null };
      this.recs.set(t, r);
      this.byId.set(r.id, r);
    }
    return r;
  }

  unicode() {
    try {
      return String(this.vscode.workspace.getConfiguration('terminal.integrated').get('unicodeVersion', '11'));
    } catch {
      return '11';
    }
  }

  /** 셸 통합이 알린 명령 시작 — 그 명령의 출력을 화면 사본에 먹인다(읽기는 이 자리에서 바로 시작해야 앞 출력을 놓치지 않는다) */
  onStart(terminal, execution) {
    if (this.stopped || !terminal || !execution) return;
    const r = this.rec(terminal);
    if (r.exec) r.exec.active = false;
    const ex = { execution, active: true, screen: null, sizer: null, why: null, started: Date.now() };
    r.exec = ex;
    let stream;
    try {
      stream = execution.read();
    } catch {
      ex.why = 'read';
      return;
    }
    const sizerP = Promise.resolve()
      .then(() => this.sizer(terminal))
      .catch(() => null);
    (async () => {
      try {
        for await (const data of stream) {
          if (!ex.active) break;
          if (!ex.screen && !ex.why) {
            ex.sizer = await sizerP;
            const size = ex.sizer && ex.sizer.size();
            try {
              if (size) ex.screen = new Screen(size, { unicode: this.unicode() });
              else ex.why = 'no_size';
            } catch {
              ex.why = 'no_size';
            }
          }
          if (!ex.screen) continue;
          ex.screen.fit(ex.sizer.size());
          ex.screen.write(data);
        }
      } catch (e) {
        this.log(`execution stream ended with an error: ${e && e.name}`);
      } finally {
        ex.active = false;
        if (r.exec === ex) r.exec = null;
        if (ex.screen) ex.screen.dispose();
        if (ex.sizer) ex.sizer.close();
      }
    })();
  }

  onEnd(terminal, execution) {
    const r = this.recs.get(terminal);
    if (r && r.exec && r.exec.execution === execution) {
      r.exec.active = false;
      r.exec = null;
    }
  }

  onClose(terminal) {
    const r = this.recs.get(terminal);
    if (!r) return;
    if (r.exec) r.exec.active = false;
    r.exec = null;
    this.recs.delete(terminal);
    this.byId.delete(r.id);
  }

  /** 화면을 읽을 수 있나 — 아니면 그 까닭(앱이 사람이 읽는 글로 바꾼다) */
  state(r) {
    const ex = r.exec;
    if (ex && ex.active && ex.screen) return { screen: true };
    if (ex && ex.active) return { screen: false, why: ex.why || 'starting' };
    return { screen: false, why: r.t.shellIntegration ? 'untracked' : 'no_shell_integration' };
  }

  // ── 요청 ──────────────────────────────────────────────────────────────────

  async handle(req) {
    if (!req || typeof req !== 'object' || Array.isArray(req) || req.v !== PROTO) return { ok: false, error: 'bad_request' };
    if (!tokenEq(req.token, this.token)) return { ok: false, error: 'unauthorized' };
    switch (req.op) {
      case 'hello':
        return {
          ok: true,
          ide: String((this.vscode.env && this.vscode.env.appName) || ''),
          app: this.app,
          ver: String(this.vscode.version || ''),
          ext: EXT_VERSION,
          ops: ['find', 'screen', 'text', 'key'],
        };
      case 'find':
        return this.find(req.pids);
      case 'screen':
        return this.screen(req.id, req.history);
      case 'text':
        if (!textOk(req.data)) return { ok: false, error: 'bad_text' };
        return this.send(req.id, req.data);
      case 'key': {
        const b = keyBytes(req.key);
        if (b === null) return { ok: false, error: 'bad_key' };
        return this.send(req.id, b);
      }
      default:
        return { ok: false, error: 'unknown_op' };
    }
  }

  /** 그 PID 들(대상 프로세스와 그 조상) 중 하나가 셸 PID 인 터미널 */
  async find(pids) {
    if (!Array.isArray(pids) || pids.length === 0 || pids.length > PIDS_MAX || !pids.every((p) => Number.isInteger(p) && p > 1)) {
      return { ok: false, error: 'bad_pids' };
    }
    const want = new Set(pids);
    for (const t of this.vscode.window.terminals || []) {
      const pid = await withTimeout(t.processId, 1000, undefined);
      if (!Number.isInteger(pid) || !want.has(pid)) continue;
      const r = this.rec(t);
      const st = this.state(r);
      const sc = r.exec && r.exec.screen;
      return {
        ok: true,
        term: { id: r.id, name: String(t.name || ''), shell_pid: pid, ...st, ...(sc ? { cols: sc.cols, rows: sc.rows } : {}) },
      };
    }
    return { ok: true, term: null };
  }

  live(id) {
    const r = typeof id === 'string' ? this.byId.get(id) : undefined;
    if (!r) return { err: { ok: false, error: 'no_terminal' } };
    const ex = r.exec;
    if (!ex || !ex.active || !ex.screen) return { err: { ok: false, error: 'no_screen', why: this.state(r).why } };
    return { r, ex };
  }

  /** 지금 화면 — `history`(0~2000)를 주면 그 위로 밀려 올라간 줄도(앱이 결과 문구를 셀 때) */
  async screen(id, history) {
    const { r, ex, err } = this.live(id);
    if (err) return err;
    if (history !== undefined && !(Number.isInteger(history) && history >= 0 && history <= 2000)) return { ok: false, error: 'bad_history' };
    ex.screen.fit(ex.sizer && ex.sizer.size());
    const text = await withTimeout(ex.screen.text(history || 0), 2000, null);
    if (text === null || r.exec !== ex) return { ok: false, error: 'no_screen', why: 'busy' };
    return { ok: true, text, cols: ex.screen.cols, rows: ex.screen.rows };
  }

  /** 글·키는 지금 도는 명령이 Claude Code 일 때만 넣는다 — 셸·다른 프로그램(그 터미널의 다른 명령)에는 넣지 않는다 */
  send(id, bytes) {
    const { r, ex, err } = this.live(id);
    if (err) return err;
    if (!isClaudeCommand(ex.execution)) return { ok: false, error: 'not_claude' };
    r.t.sendText(bytes, false);
    return { ok: true };
  }

  // ── 소켓 · 알림 파일 ─────────────────────────────────────────────────────

  serve(sock) {
    sock.setEncoding('utf8');
    sock.setTimeout(IDLE_MS, () => sock.destroy());
    sock.on('error', () => {});
    let buf = '';
    let chain = Promise.resolve();
    sock.on('data', (d) => {
      buf += d;
      let i;
      while ((i = buf.indexOf('\n')) >= 0) {
        const line = buf.slice(0, i);
        buf = buf.slice(i + 1);
        if (line.length > LINE_MAX) {
          sock.destroy();
          return;
        }
        chain = chain.then(async () => {
          let res;
          try {
            res = await this.handle(JSON.parse(line));
          } catch {
            res = { ok: false, error: 'bad_request' };
          }
          if (!sock.destroyed) sock.write(`${JSON.stringify(res)}\n`);
        });
      }
      if (buf.length > LINE_MAX) sock.destroy();
    });
  }

  listen() {
    return new Promise((resolve, reject) => {
      const sock = sockPathFor(this.dir, this.tag);
      if (process.platform !== 'win32') {
        try {
          fs.unlinkSync(sock);
        } catch {
          /* 없음 */
        }
      }
      const server = net.createServer((s) => this.serve(s));
      server.maxConnections = 8;
      server.on('error', (e) => reject(e));
      server.listen(sock, () => {
        if (process.platform !== 'win32') {
          try {
            fs.chmodSync(sock, 0o600);
          } catch {
            /* 폴더가 이미 본인 전용 */
          }
        }
        this.server = server;
        this.sock = sock;
        resolve();
      });
    });
  }

  writeFile() {
    const body = {
      v: PROTO,
      ide: String((this.vscode.env && this.vscode.env.appName) || ''),
      app: this.app,
      ver: String(this.vscode.version || ''),
      ext: EXT_VERSION,
      pid: process.pid,
      sock: this.sock,
      token: this.token,
      at: new Date().toISOString(),
    };
    const tmp = `${this.file}.${crypto.randomBytes(4).toString('hex')}.tmp`;
    fs.writeFileSync(tmp, JSON.stringify(body), { mode: 0o600 });
    fs.renameSync(tmp, this.file);
  }

  /** 꺼진 창의 알림 파일·소켓 치우기(이 폴더 안 · 같은 꼴의 이름만) */
  sweep() {
    let names = [];
    try {
      names = fs.readdirSync(this.dir);
    } catch {
      return;
    }
    for (const n of names) {
      if (!/^[a-z0-9-]+-\d+\.json$/.test(n) || path.join(this.dir, n) === this.file) continue;
      const p = path.join(this.dir, n);
      let pid = null;
      let sock = null;
      try {
        const st = fs.statSync(p);
        if (st.size > 8192) continue;
        const v = JSON.parse(fs.readFileSync(p, 'utf8'));
        pid = v.pid;
        sock = v.sock;
      } catch {
        continue;
      }
      if (pidAlive(pid)) continue;
      try {
        fs.unlinkSync(p);
      } catch {
        /* 이미 없음 */
      }
      if (typeof sock === 'string' && (path.dirname(sock) === this.dir || path.basename(sock).startsWith('conoti-ide-')) && sock.endsWith('.sock')) {
        try {
          fs.unlinkSync(sock);
        } catch {
          /* 이미 없음 */
        }
      }
    }
  }

  /** 앱 데이터 폴더가 있으면 등록(없으면 다음 확인 때) · 알림 파일이 지워졌으면 다시 쓴다 */
  async register() {
    if (this.stopped || !fs.existsSync(this.base)) return false;
    if (this.registering) return this.registering;
    this.registering = (async () => {
      try {
        if (!fs.existsSync(this.dir)) fs.mkdirSync(this.dir, { recursive: true, mode: 0o700 });
        if (process.platform !== 'win32') {
          const st = fs.statSync(this.dir);
          if (typeof process.getuid === 'function' && st.uid !== process.getuid()) throw new Error('foreign dir');
          if ((st.mode & 0o077) !== 0) fs.chmodSync(this.dir, 0o700);
        }
        if (!this.server) {
          await this.listen();
          this.sweep();
          this.log(`registered (${this.app})`);
        }
        if (!fs.existsSync(this.file)) this.writeFile();
        return true;
      } catch (e) {
        this.log(`register failed: ${e && e.code ? e.code : e && e.message}`);
        return false;
      } finally {
        this.registering = null;
      }
    })();
    return this.registering;
  }

  async start() {
    const w = this.vscode.window;
    const on = (ev, f) => {
      if (typeof ev === 'function') this.subs.push(ev(f));
    };
    on(w.onDidStartTerminalShellExecution, (e) => this.onStart(e.terminal, e.execution));
    on(w.onDidEndTerminalShellExecution, (e) => this.onEnd(e.terminal, e.execution));
    on(w.onDidCloseTerminal, (t) => this.onClose(t));
    this.timer = setInterval(() => this.register(), this.pollMs);
    if (this.timer.unref) this.timer.unref();
    return this.register();
  }

  async stop() {
    this.stopped = true;
    if (this.timer) clearInterval(this.timer);
    for (const s of this.subs.splice(0)) {
      try {
        s.dispose();
      } catch {
        /* 무시 */
      }
    }
    for (const r of this.recs.values()) if (r.exec) r.exec.active = false;
    this.recs.clear();
    this.byId.clear();
    const server = this.server;
    this.server = null;
    try {
      if (fs.existsSync(this.file) && JSON.parse(fs.readFileSync(this.file, 'utf8')).token === this.token) fs.unlinkSync(this.file);
    } catch {
      /* 이미 없음 */
    }
    if (server) await new Promise((res) => server.close(() => res()));
    if (this.sock && process.platform !== 'win32') {
      try {
        fs.unlinkSync(this.sock);
      } catch {
        /* 이미 없음 */
      }
    }
  }

  /** 상태(명령 "연결 상태 보기") — 터미널 글은 싣지 않는다 */
  status() {
    let screens = 0;
    for (const r of this.recs.values()) if (r.exec && r.exec.active && r.exec.screen) screens++;
    return {
      registered: !!this.server && fs.existsSync(this.file),
      appFound: fs.existsSync(this.base),
      dir: this.dir,
      terminals: (this.vscode.window.terminals || []).length,
      screens,
    };
  }
}

/**
 * 셸 통합이 알린 명령 줄(`execution.commandLine.value`)의 실행 이름이 claude 인가 — 앞의 `이름=값`·`env`·`command`·`exec` 는 건너뛰고,
 * 경로는 마지막 마디만 본다(`/opt/homebrew/bin/claude` · `claude.exe`). `npx`·`bunx`·`pnpx` 는 다음 낱말이 claude 패키지일 때. 명령 줄을 모르면 아니다
 */
function isClaudeCommand(execution) {
  const cl = execution && execution.commandLine;
  const v = cl && typeof cl.value === 'string' ? cl.value : '';
  const words = v.trim().split(/\s+/).filter(Boolean).map((w) => w.replace(/^['"]+|['"]+$/g, ''));
  let i = 0;
  while (i < words.length && (/^[A-Za-z_][A-Za-z0-9_]*=/.test(words[i]) || ['env', 'command', 'exec'].includes(words[i]))) i += 1;
  const base = (w) => String(w || '').split(/[\\/]/).pop().toLowerCase();
  const b = base(words[i]);
  if (b === 'claude' || b === 'claude.exe') return true;
  if (['npx', 'bunx', 'pnpx'].includes(b)) return /^@anthropic-ai\/claude-code(@[\w.-]+)?$/.test(words[i + 1] || '');
  return false;
}

module.exports = { Bridge, dataDir, sockPathFor, tokenEq, pidAlive, isClaudeCommand, PROTO, DIR_NAME, EXT_VERSION };
