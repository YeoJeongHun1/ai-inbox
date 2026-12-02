'use strict';
// 통로 시험 — 가짜 vscode(터미널·셸 통합 이벤트) · 실제 유닉스 소켓 · 실제 화면 엔진(xterm headless)
const test = require('node:test');
const assert = require('node:assert');
const fs = require('fs');
const net = require('net');
const os = require('os');
const path = require('path');

const { Bridge, dataDir, sockPathFor, tokenEq, isClaudeCommand, PROTO } = require('../lib/bridge');
const { KEYS, keyBytes, textOk, TEXT_MAX } = require('../lib/keys');
const { Screen } = require('../lib/screen');
const { openSize, TTY_RE } = require('../lib/tty');

function emitter() {
  const ls = [];
  const f = (cb) => {
    ls.push(cb);
    return { dispose: () => ls.splice(ls.indexOf(cb), 1) };
  };
  f.fire = (x) => ls.slice().forEach((cb) => cb(x));
  f.count = () => ls.length;
  return f;
}

function fakeVscode() {
  return {
    window: {
      terminals: [],
      onDidStartTerminalShellExecution: emitter(),
      onDidEndTerminalShellExecution: emitter(),
      onDidCloseTerminal: emitter(),
    },
    env: { appName: 'Test Code', uriScheme: 'vscode' },
    version: '1.99.0',
    workspace: { getConfiguration: () => ({ get: (_k, d) => d }) },
  };
}

function fakeTerminal(pid, name = 'zsh', si = true) {
  const sent = [];
  return { name, processId: Promise.resolve(pid), shellIntegration: si ? {} : undefined, sent, sendText: (t, ex) => sent.push([t, ex]) };
}

function fakeExecution(commandLine = 'claude') {
  const q = [];
  let wake = null;
  let done = false;
  const iter = {
    [Symbol.asyncIterator]() {
      return {
        next: async () => {
          while (!q.length && !done) await new Promise((r) => (wake = r));
          if (q.length) return { value: q.shift(), done: false };
          return { value: undefined, done: true };
        },
        return: async () => {
          done = true;
          return { value: undefined, done: true };
        },
      };
    },
  };
  return {
    commandLine: commandLine === null ? undefined : { value: commandLine, isTrusted: true, confidence: 2 },
    read: () => iter,
    push(d) {
      q.push(d);
      if (wake) wake();
    },
    end() {
      done = true;
      if (wake) wake();
    },
  };
}

const fixedSizer = (cols, rows) => async () => ({ size: () => ({ cols, rows }), close() {} });

function tmpBase() {
  return fs.mkdtempSync(path.join(os.tmpdir(), 'cib-'));
}

function call(sock, obj) {
  return new Promise((resolve, reject) => {
    const c = net.createConnection(sock);
    let buf = '';
    c.setEncoding('utf8');
    c.on('data', (d) => {
      buf += d;
      const i = buf.indexOf('\n');
      if (i >= 0) {
        c.end();
        resolve(JSON.parse(buf.slice(0, i)));
      }
    });
    c.on('error', reject);
    c.write(`${typeof obj === 'string' ? obj : JSON.stringify(obj)}\n`);
  });
}

const tick = (ms = 30) => new Promise((r) => setTimeout(r, ms));

// 실패한 시험이 통로를 열어 둔 채 끝나도 시험 프로세스가 끝나게
const opened = [];
test.after(async () => {
  for (const b of opened) await b.stop().catch(() => {});
});
const track = (b) => (opened.push(b), b);

async function setup({ cols = 40, rows = 8 } = {}) {
  const base = tmpBase();
  const vs = fakeVscode();
  const b = track(new Bridge({ vscode: vs, base, sizer: fixedSizer(cols, rows), pollMs: 60000 }));
  await b.start();
  const info = JSON.parse(fs.readFileSync(b.file, 'utf8'));
  const req = (o) => call(info.sock, { v: PROTO, token: info.token, ...o });
  return { base, vs, b, info, req };
}

test('keys: 정해진 다섯 키만 · tmux 와 같은 바이트', () => {
  assert.deepStrictEqual(Object.keys(KEYS).sort(), ['BSpace', 'BTab', 'C-s', 'Enter', 'Escape']);
  assert.strictEqual(keyBytes('BTab'), '\x1b[Z');
  assert.strictEqual(keyBytes('C-s'), '\x13');
  assert.strictEqual(keyBytes('Enter'), '\r');
  assert.strictEqual(keyBytes('C-c'), null);
  assert.strictEqual(keyBytes('toString'), null);
  assert.strictEqual(keyBytes(undefined), null);
});

test('keys: 글은 제어 글자·줄바꿈 없이 짧게만', () => {
  assert.ok(textOk('/model claude-opus-5-5'));
  assert.ok(textOk('/effort xhigh'));
  assert.ok(textOk('한글 ❯'));
  for (const bad of ['', 'a\nb', 'a\rb', '\x1b[Z', 'x\x7f', 'x\u0085', 'x'.repeat(TEXT_MAX + 1), 12, null]) assert.ok(!textOk(bad), JSON.stringify(bad));
});

test('dataDir: 앱과 같은 규칙 · AI_INBOX_DATA_DIR 우선', () => {
  assert.strictEqual(dataDir({}, 'darwin', '/Users/u'), '/Users/u/Library/Application Support/com.yeojeonghun.ai-inbox');
  assert.strictEqual(dataDir({}, 'linux', '/home/u'), '/home/u/.local/share/com.yeojeonghun.ai-inbox');
  assert.strictEqual(dataDir({ XDG_DATA_HOME: '/x' }, 'linux', '/home/u'), '/x/com.yeojeonghun.ai-inbox');
  assert.strictEqual(dataDir({ AI_INBOX_DATA_DIR: '/t/d' }, 'darwin', '/Users/u'), '/t/d');
  assert.strictEqual(dataDir({ AI_INBOX_DATA_DIR: '  ' }, 'darwin', '/Users/u'), '/Users/u/Library/Application Support/com.yeojeonghun.ai-inbox');
});

test('sockPathFor: 경로가 길면 사용자 임시 폴더로', () => {
  assert.strictEqual(sockPathFor('/a/ide-bridge', 'vscode-1', 'darwin', '/tmpx'), '/a/ide-bridge/vscode-1.sock');
  const long = `/${'x'.repeat(120)}/ide-bridge`;
  assert.strictEqual(sockPathFor(long, 'vscode-1', 'darwin', '/tmpx'), '/tmpx/conoti-ide-vscode-1.sock');
});

test('tokenEq: 길이가 다르거나 문자열이 아니면 거짓', () => {
  assert.ok(tokenEq('abc', 'abc'));
  assert.ok(!tokenEq('abc', 'abd'));
  assert.ok(!tokenEq('abc', 'abcd'));
  assert.ok(!tokenEq(undefined, 'abc'));
});

test('앱 데이터 폴더가 없으면 아무것도 만들지 않는다', async () => {
  const base = path.join(tmpBase(), 'none');
  const b = track(new Bridge({ vscode: fakeVscode(), base, sizer: fixedSizer(40, 8), pollMs: 60000 }));
  assert.strictEqual(await b.start(), false);
  assert.ok(!fs.existsSync(base));
  assert.strictEqual(b.server, null);
  await b.stop();
});

test('등록: 폴더 700 · 알림 파일 600 · 소켓 600 · 끄면 치운다', async () => {
  const { b, info } = await setup();
  assert.strictEqual(fs.statSync(b.dir).mode & 0o777, 0o700);
  assert.strictEqual(fs.statSync(b.file).mode & 0o777, 0o600);
  assert.strictEqual(fs.statSync(info.sock).mode & 0o777, 0o600);
  assert.strictEqual(info.v, 1);
  assert.strictEqual(info.app, 'vscode');
  assert.strictEqual(info.pid, process.pid);
  assert.match(info.token, /^[0-9a-f]{64}$/);
  assert.match(path.basename(b.file), /^vscode-\d+\.json$/);
  await b.stop();
  assert.ok(!fs.existsSync(b.file));
  assert.ok(!fs.existsSync(info.sock));
});

test('꺼진 창의 알림 파일·소켓은 치우고 산 창의 것은 둔다', async () => {
  const base = tmpBase();
  const dir = path.join(base, 'ide-bridge');
  fs.mkdirSync(dir, { mode: 0o700 });
  const dead = path.join(dir, 'cursor-999999.json');
  const deadSock = path.join(dir, 'cursor-999999.sock');
  fs.writeFileSync(dead, JSON.stringify({ v: 1, pid: 999999, sock: deadSock, token: 'x' }));
  fs.writeFileSync(deadSock, '');
  const alive = path.join(dir, `windsurf-${process.ppid}.json`);
  fs.writeFileSync(alive, JSON.stringify({ v: 1, pid: process.ppid, sock: path.join(dir, 'w.sock'), token: 'y' }));
  const other = path.join(dir, 'notes.txt');
  fs.writeFileSync(other, 'keep');
  const b = track(new Bridge({ vscode: fakeVscode(), base, sizer: fixedSizer(40, 8), pollMs: 60000 }));
  await b.start();
  assert.ok(!fs.existsSync(dead));
  assert.ok(!fs.existsSync(deadSock));
  assert.ok(fs.existsSync(alive));
  assert.ok(fs.existsSync(other));
  await b.stop();
});

test('알림 파일이 지워지면 다음 확인 때 다시 쓴다', async () => {
  const { b } = await setup();
  fs.unlinkSync(b.file);
  await b.register();
  assert.ok(fs.existsSync(b.file));
  await b.stop();
});

test('토큰·판·꼴이 틀리면 거절', async () => {
  const { b, info } = await setup();
  assert.deepStrictEqual(await call(info.sock, { v: 1, token: 'nope', op: 'hello' }), { ok: false, error: 'unauthorized' });
  assert.deepStrictEqual(await call(info.sock, { v: 2, token: info.token, op: 'hello' }), { ok: false, error: 'bad_request' });
  assert.deepStrictEqual(await call(info.sock, 'not json'), { ok: false, error: 'bad_request' });
  assert.deepStrictEqual(await call(info.sock, { v: 1, token: info.token, op: 'exec', cmd: 'ls' }), { ok: false, error: 'unknown_op' });
  const h = await call(info.sock, { v: 1, token: info.token, op: 'hello' });
  assert.strictEqual(h.ok, true);
  assert.strictEqual(h.ide, 'Test Code');
  assert.deepStrictEqual(h.ops, ['find', 'screen', 'text', 'key']);
  await b.stop();
});

test('find: 조상 PID 중 셸 PID 인 터미널 · 명령이 돌기 전엔 화면 없음(까닭)', async () => {
  const { b, vs, req } = await setup();
  const t1 = fakeTerminal(4101, 'zsh');
  const t2 = fakeTerminal(4202, 'bash', false);
  vs.window.terminals.push(t1, t2);
  assert.deepStrictEqual(await req({ op: 'find', pids: [9999, 1234] }), { ok: true, term: null });
  const f1 = await req({ op: 'find', pids: [5000, 4101, 300] });
  assert.strictEqual(f1.term.name, 'zsh');
  assert.strictEqual(f1.term.shell_pid, 4101);
  assert.strictEqual(f1.term.screen, false);
  assert.strictEqual(f1.term.why, 'untracked');
  const f2 = await req({ op: 'find', pids: [4202] });
  assert.strictEqual(f2.term.why, 'no_shell_integration');
  for (const bad of [[], 'x', [1.5], [0], Array.from({ length: 65 }, (_, i) => i + 2)]) assert.strictEqual((await req({ op: 'find', pids: bad })).error, 'bad_pids');
  await b.stop();
});

test('screen: 셸 통합 출력으로 화면을 다시 만든다(덮어 그리기·한글 폭·줄 끝 공백 뗌)', async () => {
  const { b, vs, req } = await setup({ cols: 30, rows: 6 });
  const t = fakeTerminal(4301);
  vs.window.terminals.push(t);
  const ex = fakeExecution();
  vs.window.onDidStartTerminalShellExecution.fire({ terminal: t, execution: ex });
  ex.push('first line\r\n');
  ex.push(`${'─'.repeat(30)}\r\n❯ 한글 초안   \r\n${'─'.repeat(30)}\r\n  ? for shortcuts`);
  ex.push('\x1b[2A\r❯ \x1b[K/model opus');
  await tick();
  const id = (await req({ op: 'find', pids: [4301] })).term.id;
  const s = await req({ op: 'screen', id });
  assert.strictEqual(s.ok, true);
  assert.strictEqual(s.cols, 30);
  assert.deepStrictEqual(s.text.split('\n'), ['first line', '─'.repeat(30), '❯ /model opus', '─'.repeat(30), '  ? for shortcuts', '']);
  const f = await req({ op: 'find', pids: [4301] });
  assert.strictEqual(f.term.screen, true);
  assert.strictEqual(f.term.cols, 30);
  ex.end();
  await b.stop();
});

test('screen: history 를 주면 화면 위로 밀려 올라간 줄도 준다(결과 문구 세기용)', async () => {
  const { b, vs, req } = await setup({ cols: 30, rows: 3 });
  const t = fakeTerminal(4351);
  vs.window.terminals.push(t);
  const ex = fakeExecution();
  vs.window.onDidStartTerminalShellExecution.fire({ terminal: t, execution: ex });
  ex.push('Set effort level to low\r\na\r\nb\r\nc\r\nSet effort level to high\r\nd');
  await tick();
  const id = (await req({ op: 'find', pids: [4351] })).term.id;
  const now = await req({ op: 'screen', id });
  assert.deepStrictEqual(now.text.split('\n'), ['c', 'Set effort level to high', 'd']);
  const h = await req({ op: 'screen', id, history: 300 });
  assert.strictEqual(h.text.split('\n').filter((l) => l.startsWith('Set effort level to')).length, 2);
  assert.strictEqual(h.text.split('\n').slice(-3).join('\n'), now.text);
  assert.strictEqual((await req({ op: 'screen', id, history: -1 })).error, 'bad_history');
  assert.strictEqual((await req({ op: 'screen', id, history: 5000 })).error, 'bad_history');
  ex.end();
  await b.stop();
});

test('screen: 크기가 바뀌면 그 뒤 출력부터 새 크기', async () => {
  const base = tmpBase();
  const vs = fakeVscode();
  let size = { cols: 20, rows: 4 };
  const b = track(new Bridge({ vscode: vs, base, sizer: async () => ({ size: () => size, close() {} }), pollMs: 60000 }));
  await b.start();
  const info = JSON.parse(fs.readFileSync(b.file, 'utf8'));
  const t = fakeTerminal(4401);
  vs.window.terminals.push(t);
  const ex = fakeExecution();
  vs.window.onDidStartTerminalShellExecution.fire({ terminal: t, execution: ex });
  ex.push('abc');
  await tick();
  size = { cols: 50, rows: 5 };
  ex.push(`\x1b[2J\x1b[H${'x'.repeat(45)}`);
  await tick();
  const id = (await call(info.sock, { v: 1, token: info.token, op: 'find', pids: [4401] })).term.id;
  const s = await call(info.sock, { v: 1, token: info.token, op: 'screen', id });
  assert.strictEqual(s.cols, 50);
  assert.strictEqual(s.rows, 5);
  assert.strictEqual(s.text.split('\n')[0], 'x'.repeat(45));
  ex.end();
  await b.stop();
});

test('text·key: 화면을 읽는(명령이 도는) 터미널에만 · 정해진 바이트 그대로 · sendText(…, false)', async () => {
  const { b, vs, req } = await setup();
  const t = fakeTerminal(4501);
  const idle = fakeTerminal(4502);
  vs.window.terminals.push(t, idle);
  const idleId = (await req({ op: 'find', pids: [4502] })).term.id;
  const r0 = await req({ op: 'text', id: idleId, data: '/model opus' });
  assert.strictEqual(r0.error, 'no_screen');
  assert.strictEqual(r0.why, 'untracked');
  assert.deepStrictEqual(idle.sent, []);
  const ex = fakeExecution();
  vs.window.onDidStartTerminalShellExecution.fire({ terminal: t, execution: ex });
  ex.push('claude\r\n');
  await tick();
  const id = (await req({ op: 'find', pids: [4501] })).term.id;
  assert.deepStrictEqual(await req({ op: 'text', id, data: '/effort high' }), { ok: true });
  for (const k of ['C-s', 'BTab', 'BSpace', 'Escape', 'Enter']) assert.deepStrictEqual(await req({ op: 'key', id, key: k }), { ok: true });
  assert.strictEqual((await req({ op: 'key', id, key: 'C-c' })).error, 'bad_key');
  assert.strictEqual((await req({ op: 'text', id, data: 'ls\n' })).error, 'bad_text');
  assert.strictEqual((await req({ op: 'text', id: 'nope', data: 'x' })).error, 'no_terminal');
  assert.deepStrictEqual(t.sent, [
    ['/effort high', false],
    ['\x13', false],
    ['\x1b[Z', false],
    ['\x7f', false],
    ['\x1b', false],
    ['\r', false],
  ]);
  // 명령이 끝나면(빈 셸 프롬프트) 더는 넣지 않는다
  vs.window.onDidEndTerminalShellExecution.fire({ terminal: t, execution: ex });
  ex.end();
  await tick();
  assert.strictEqual((await req({ op: 'key', id, key: 'Enter' })).error, 'no_screen');
  assert.strictEqual(t.sent.length, 6);
  await b.stop();
});

test('text·key: 지금 도는 명령이 claude 가 아니면 넣지 않는다(not_claude) — 화면 읽기는 그대로', async () => {
  const { b, vs, req } = await setup();
  for (const [pid, cmd] of [[4601, 'vim notes.md'], [4602, 'ssh host claude'], [4603, null], [4604, 'python3 -c "import claude"']]) {
    const t = fakeTerminal(pid);
    vs.window.terminals.push(t);
    const ex = fakeExecution(cmd);
    vs.window.onDidStartTerminalShellExecution.fire({ terminal: t, execution: ex });
    ex.push('x\r\n');
    await tick();
    const id = (await req({ op: 'find', pids: [pid] })).term.id;
    assert.strictEqual((await req({ op: 'screen', id })).ok, true, `${cmd}: 화면은 읽는다`);
    assert.strictEqual((await req({ op: 'text', id, data: '/model opus' })).error, 'not_claude', String(cmd));
    assert.strictEqual((await req({ op: 'key', id, key: 'Enter' })).error, 'not_claude', String(cmd));
    assert.deepStrictEqual(t.sent, [], String(cmd));
    ex.end();
  }
  await b.stop();
});

test('isClaudeCommand: 실행 이름만 본다(경로·환경 변수·npx 패키지)', () => {
  const yes = ['claude', 'claude --resume abc', '/opt/homebrew/bin/claude', 'FOO=1 BAR=2 claude', 'env FOO=1 claude -c', "'claude'", 'C:\\tools\\claude.exe', 'npx @anthropic-ai/claude-code', 'bunx @anthropic-ai/claude-code@2.1.0'];
  const no = ['', 'vim claude', 'ssh host claude', 'claudex', 'npx cowsay', 'echo claude', 'bash -c claude', 'sudo claude'];
  for (const v of yes) assert.strictEqual(isClaudeCommand({ commandLine: { value: v } }), true, v);
  for (const v of no) assert.strictEqual(isClaudeCommand({ commandLine: { value: v } }), false, v);
  assert.strictEqual(isClaudeCommand({}), false);
  assert.strictEqual(isClaudeCommand(undefined), false);
});

test('터미널을 닫으면 그 id 는 사라진다', async () => {
  const { b, vs, req } = await setup();
  const t = fakeTerminal(4601);
  vs.window.terminals.push(t);
  const ex = fakeExecution();
  vs.window.onDidStartTerminalShellExecution.fire({ terminal: t, execution: ex });
  ex.push('x');
  await tick();
  const id = (await req({ op: 'find', pids: [4601] })).term.id;
  vs.window.terminals.length = 0;
  vs.window.onDidCloseTerminal.fire(t);
  ex.end();
  assert.strictEqual((await req({ op: 'screen', id })).error, 'no_terminal');
  await b.stop();
});

test('크기를 모르는 터미널은 화면 없음(no_size) — 넣지도 않는다', async () => {
  const base = tmpBase();
  const vs = fakeVscode();
  const b = track(new Bridge({ vscode: vs, base, sizer: async () => null, pollMs: 60000 }));
  await b.start();
  const info = JSON.parse(fs.readFileSync(b.file, 'utf8'));
  const t = fakeTerminal(4701);
  vs.window.terminals.push(t);
  const ex = fakeExecution();
  vs.window.onDidStartTerminalShellExecution.fire({ terminal: t, execution: ex });
  ex.push('x');
  await tick();
  const f = await call(info.sock, { v: 1, token: info.token, op: 'find', pids: [4701] });
  assert.strictEqual(f.term.screen, false);
  assert.strictEqual(f.term.why, 'no_size');
  assert.strictEqual((await call(info.sock, { v: 1, token: info.token, op: 'key', id: f.term.id, key: 'Enter' })).error, 'no_screen');
  assert.deepStrictEqual(t.sent, []);
  ex.end();
  await b.stop();
});

test('너무 긴 줄은 연결을 끊는다', async () => {
  const { b, info } = await setup();
  const closed = await new Promise((resolve) => {
    const c = net.createConnection(info.sock);
    c.on('close', () => resolve(true));
    c.on('error', () => resolve(true));
    c.write('x'.repeat(70 * 1024));
  });
  assert.ok(closed);
  await b.stop();
});

test('Screen: 확인 창 꼴과 유니코드 11 폭', async () => {
  const s = new Screen({ cols: 12, rows: 3 });
  s.write('가나다라마바\r\n😀x');
  const lines = (await s.text()).split('\n');
  assert.strictEqual(lines[0], '가나다라마바');
  assert.strictEqual(lines[1], '😀x');
  s.dispose();
  assert.strictEqual(await s.text(), null);
  assert.throws(() => new Screen({ cols: 0, rows: 3 }));
});

test('tty: 장치 경로 꼴만 연다', () => {
  assert.ok(TTY_RE.test('/dev/ttys003'));
  assert.ok(TTY_RE.test('/dev/pts/12'));
  for (const bad of ['/dev/null', '/etc/passwd', '/dev/ttys003/../null', 'ttys003', '/dev/console']) {
    assert.ok(!TTY_RE.test(bad), bad);
    assert.strictEqual(openSize(bad), null);
  }
});
