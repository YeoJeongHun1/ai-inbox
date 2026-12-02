'use strict';
// Conoti AI — 터미널 세션 연결(VS Code · Cursor · Windsurf · VSCodium 공용). 본체는 lib/bridge.js.

const vscode = require('vscode');
const { Bridge, dataDir } = require('./lib/bridge');

let bridge = null;

function activate(context) {
  const out = vscode.window.createOutputChannel('Conoti AI Bridge', { log: true });
  bridge = new Bridge({ vscode, base: dataDir(), log: (m) => out.info(m) });
  bridge.start();
  context.subscriptions.push(
    out,
    vscode.commands.registerCommand('conotiBridge.status', () => {
      const s = bridge.status();
      const ko = String(vscode.env.language || '').startsWith('ko');
      const msg = !s.appFound
        ? ko
          ? 'Conoti AI 앱 데이터 폴더가 없어 기다리는 중입니다(앱을 설치·실행하면 30초 안에 연결).'
          : 'Waiting for the Conoti AI app data folder (connects within 30 s after the app is installed and started).'
        : s.registered
          ? ko
            ? `Conoti AI 와 연결됨 — 터미널 ${s.terminals}개 · 화면을 읽는 명령 ${s.screens}개. 확장이 켜지기 전에 시작한 명령은 화면을 읽지 못합니다.`
            : `Connected to Conoti AI — ${s.terminals} terminal(s), ${s.screens} running command(s) readable. Commands started before the extension was active are not readable.`
          : ko
            ? '연결하지 못했습니다 — 출력 창 "Conoti AI Bridge" 를 보세요.'
            : 'Not connected — see the "Conoti AI Bridge" output channel.';
      vscode.window.showInformationMessage(msg);
    }),
  );
}

async function deactivate() {
  if (bridge) await bridge.stop();
  bridge = null;
}

module.exports = { activate, deactivate };
