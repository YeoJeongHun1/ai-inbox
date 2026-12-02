// 코노티 로그인 화면 문구 — Rust(account_login)가 보내는 코드·이유·저장 위치를 모두 안내하고, 말투는 앱과 같다. `npm test`
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { LOGIN, LOGIN_ERR, LOGIN_OUT, LOGIN_STORE, loginErrorText, planLabel } from "../src/loginText.ts";

const read = (p: string) => readFileSync(new URL(`../${p}`, import.meta.url), "utf8");
const rustMod = read("src-tauri/src/account_login/mod.rs");
const rustStore = read("src-tauri/src/account_login/store.rs");

function rustList(name: string): string[] {
  const m = new RegExp(`pub const ${name}: \\[&str; \\d+\\] = \\[([^\\]]*)\\];`).exec(rustMod);
  assert.ok(m, `mod.rs 의 ${name}`);
  return [...m[1].matchAll(/"([^"]+)"/g)].map((x) => x[1]);
}

test("Rust 오류 코드·로그아웃 이유·저장 위치마다 화면 문구가 있다(빠짐도 남는 것도 없음)", () => {
  const codes = rustList("ERROR_CODES");
  assert.ok(codes.length >= 10);
  assert.deepEqual(Object.keys(LOGIN_ERR).sort(), [...codes].sort());
  const reasons = rustList("OUT_REASONS");
  assert.deepEqual(Object.keys(LOGIN_OUT).sort(), [...reasons].sort());
  const en = /pub enum StoreKind \{([\s\S]*?)\n\}/.exec(rustStore);
  assert.ok(en, "store.rs 의 StoreKind");
  const kinds = [...en[1].matchAll(/^\s+([A-Z][A-Za-z]+),$/gm)].map((x) => x[1].replace(/([a-z])([A-Z])/g, "$1_$2").toLowerCase());
  assert.deepEqual(Object.keys(LOGIN_STORE).sort(), kinds.sort());
});

test("앱과 같은 말투(…합니다 · …하세요) — 모르는 코드는 일반 문장", () => {
  for (const [k, v] of [...Object.entries(LOGIN_ERR), ...Object.entries(LOGIN_OUT)]) {
    assert.match(v, /(니다|세요)\.$/, `${k}: ${v}`);
  }
  for (const k of ["intro", "googleOnly", "signingBody", "logoutBody", "unavailableBody", "memoryWarn", "stuckWarn", "linkMismatch", "fileNote", "planNote"] as const) {
    assert.match(LOGIN[k], /(니다|세요)\.$/, k);
  }
  assert.equal(loginErrorText("SOMETHING_NEW"), LOGIN_ERR.HTTP);
  assert.equal(planLabel("ai_pro"), "AI Pro");
  assert.equal(planLabel(null), "—");
  assert.equal(planLabel("brand_new"), "brand_new");
});

test("구글 외 가입자 안내 · 로그인과 PC 연결을 가르는 문구", () => {
  assert.ok(LOGIN.googleOnly.startsWith("가입한 방식(구글)으로만 같은 계정으로 들어갑니다 — 폰에서 다른 방식"));
  assert.ok(LOGIN.googleOnly.includes("별개 계정이 만들어질 수 있습니다"));
  assert.ok(LOGIN.vsLink.includes("로그인 = 공지·알림 등 코노티 기능"));
  assert.ok(LOGIN.vsLink.includes("PC 연결") && LOGIN.vsLink.includes("AI 작업 원격"));
  assert.ok(LOGIN.intro.includes("하지 않아도 AI 작업 모으기·폰 연결·원격은 지금처럼 동작합니다"));
  assert.equal(LOGIN_OUT.revoked, "다른 곳에서 로그아웃되었습니다. 다시 로그인하세요.");
  assert.equal(LOGIN_OUT.reused, "보안을 위해 로그아웃되었습니다. 다시 로그인하세요.");
  // 서비스 쪽이 아직 열리지 않았을 때 — 이 판에 기능은 들어 있고, 열리지 않았다는 것과 다른 기능은 그대로라는 것을 함께 말한다(날짜 약속 없음)
  assert.ok(LOGIN.unavailableTitle.includes("데스크톱 로그인이 아직 열리지 않았습니다"));
  assert.ok(LOGIN.unavailableBody.includes("이 판에는 로그인 기능이 들어 있지만") && LOGIN.unavailableBody.includes("다른 기능은 그대로"));
  assert.ok(LOGIN.intro.includes("아직 열리지 않았으면 눌러도 안내만 보입니다"));
  for (const t of [LOGIN.unavailableTitle, LOGIN.unavailableBody, LOGIN.intro]) {
    assert.ok(!/\d{4}-\d{2}|\d+월|곧 /.test(t), `날짜·시기 약속 없음: ${t}`);
  }
  // 기존 계정 연결 절은 'PC 연결'로 이름을 갈라 둔다
  const remote = read("src/remoteText.ts");
  assert.ok(remote.includes('title: "코노티 계정 — PC 연결"'));
});

test("화면·명령·이벤트 이름이 Rust 와 같다", () => {
  const lib = read("src-tauri/src/lib.rs");
  const api = read("src/api.ts");
  for (const c of ["login_state", "login_start", "login_cancel", "logout", "login_refresh_now"]) {
    assert.ok(lib.includes(`account_login::${c},`), `lib.rs 에 ${c}`);
    assert.ok(api.includes(`invoke<LoginState>("${c}")`), `api.ts 에 ${c}`);
  }
  assert.match(rustMod, /pub const EVENT: &str = "login-state";/);
  assert.ok(read("src/components/LoginSection.tsx").includes('listen<LoginState>("login-state"'));
  const idx = read("src/settingsIndex.ts");
  for (const id of ["login-start", "login-store", "login-logout"]) {
    assert.ok(idx.includes(`id: "${id}"`), `색인 ${id}`);
    assert.ok(read("src/components/LoginSection.tsx").includes(`data-set-id="${id}"`), `화면 ${id}`);
  }
});

test("저장 값 삭제 실패는 [다시 시도](지우기·서버 폐기 다시)로 — 막다른 길이 없다 · 안내 칸은 Rust 상태와 같다", () => {
  const ui = read("src/components/LoginSection.tsx");
  assert.ok(ui.includes('st.code === "STORE_DELETE"'));
  assert.match(ui, /delFail \?[\s\S]*?run\(api\.logout\)[\s\S]*?LOGIN\.tryAgain/);
  assert.ok(LOGIN_ERR.STORE_DELETE.includes("[다시 시도]") && LOGIN.tryAgain === "다시 시도");
  const api = read("src/api.ts");
  for (const f of ["refresh_stuck", "link_mismatch"]) {
    assert.ok(rustMod.includes(`${f}: bool,`), `Rust LoginState 에 ${f}`);
    assert.ok(api.includes(`${f}: boolean;`), `api.ts 에 ${f}`);
    assert.ok(ui.includes(`st.${f} &&`), `화면이 ${f} 를 안내`);
  }
});

test("로그인 화면 코드에 개발 서버 주소가 없다", () => {
  const relay = read("src-tauri/src/relay/mod.rs");
  const dev = /pub const DEV_HOST: &str = "([^"]+)";/.exec(relay)?.[1] ?? "";
  assert.ok(dev.length > 0);
  for (const p of ["src/loginText.ts", "src/components/LoginSection.tsx", "src-tauri/src/account_login/mod.rs", "src-tauri/src/account_login/http.rs"]) {
    assert.ok(!read(p).includes(dev), p);
  }
});
