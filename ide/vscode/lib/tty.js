'use strict';
// 셸 PID → 그 터미널(tty) → 크기(열·행). 확장 API 에는 통합 터미널의 크기를 알리는 안정 API 가 없어(1.93 ~ 1.140 대조)
// tty 에 직접 묻는다: 쓰기 전용(O_NOCTTY · O_NONBLOCK)으로 열어 크기만 묻고(ioctl TIOCGWINSZ) 읽지도 쓰지도 않는다.

const { execFile } = require('child_process');
const fs = require('fs');
const tty = require('tty');

const TTY_RE = /^\/dev\/(ttys?\d+|pts\/\d+)$/;

/** @returns {Promise<string|null>} `/dev/ttys003` · `/dev/pts/3` */
function ttyOfPid(pid, platform = process.platform) {
  return new Promise((resolve) => {
    if (!Number.isInteger(pid) || pid <= 1) return resolve(null);
    if (platform === 'linux') {
      try {
        const p = fs.readlinkSync(`/proc/${pid}/fd/0`);
        return resolve(TTY_RE.test(p) ? p : null);
      } catch {
        return resolve(null);
      }
    }
    if (platform !== 'darwin' && platform !== 'freebsd') return resolve(null);
    execFile('/bin/ps', ['-o', 'tty=', '-p', String(pid)], { timeout: 3000 }, (err, out) => {
      const t = String(out || '').trim();
      if (err || !t || t === '??' || t === '-') return resolve(null);
      const p = t.startsWith('/dev/') ? t : `/dev/${t}`;
      resolve(TTY_RE.test(p) ? p : null);
    });
  });
}

/** 크기만 묻는 손잡이 — 못 열면 null */
function openSize(p) {
  if (typeof p !== 'string' || !TTY_RE.test(p)) return null;
  let fd;
  try {
    fd = fs.openSync(p, fs.constants.O_WRONLY | fs.constants.O_NOCTTY | fs.constants.O_NONBLOCK);
    if (!tty.isatty(fd)) {
      fs.closeSync(fd);
      return null;
    }
    const ws = new tty.WriteStream(fd);
    ws.on('error', () => {});
    return {
      size() {
        try {
          const [cols, rows] = ws.getWindowSize();
          return cols > 0 && rows > 0 ? { cols, rows } : null;
        } catch {
          return null;
        }
      },
      close() {
        try {
          ws.destroy();
        } catch {
          /* 이미 닫힘 */
        }
      },
    };
  } catch {
    if (fd !== undefined) {
      try {
        fs.closeSync(fd);
      } catch {
        /* 이미 닫힘 */
      }
    }
    return null;
  }
}

/** 그 터미널(셸 PID)의 크기 손잡이 */
async function sizerOf(terminal) {
  const pid = await terminal.processId;
  const p = await ttyOfPid(pid);
  return p ? openSize(p) : null;
}

module.exports = { ttyOfPid, openSize, sizerOf, TTY_RE };
