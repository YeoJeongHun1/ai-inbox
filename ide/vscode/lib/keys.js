'use strict';
// 앱이 보내는 키 이름 → 터미널에 넣을 바이트. tmux `send-keys` 가 보내는 것과 같은 바이트(옛 꼴 — 확장 키 보고 없이)다.
// 이 목록 밖의 키·제어 글자는 받지 않는다(통로를 좁게 — SECURITY.md "IDE 확장 연결").

const KEYS = Object.freeze({
  Enter: '\r',
  BTab: '\x1b[Z', // Shift+Tab — Claude Code 권한 모드 순환
  'C-s': '\x13', // Ctrl+S — 입력 칸의 쓰던 글 보관·꺼내기
  BSpace: '\x7f',
  Escape: '\x1b',
});

/** 글자 그대로 넣는 글의 최대 길이(앱은 `/model <이름>`·`/effort <값>` 만 보낸다) */
const TEXT_MAX = 256;

function keyBytes(name) {
  return typeof name === 'string' && Object.prototype.hasOwnProperty.call(KEYS, name) ? KEYS[name] : null;
}

/** 글자 그대로 넣을 글인가 — 비지 않고 짧고, 제어 글자(C0 · DEL · C1 — 줄바꿈·ESC 포함)가 없다 */
function textOk(s) {
  // eslint-disable-next-line no-control-regex
  return typeof s === 'string' && s.length > 0 && s.length <= TEXT_MAX && !/[\u0000-\u001f\u007f-\u009f]/.test(s);
}

module.exports = { KEYS, TEXT_MAX, keyBytes, textOk };
