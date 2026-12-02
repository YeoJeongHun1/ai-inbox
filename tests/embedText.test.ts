// 코노티 창(웹뷰 셸) 화면 문구·이름 — Rust(embed)가 보내는 코드·이유를 모두 안내하고, 로그인한 상태에서만 켜진다. `npm test`
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { EMBED, EMBED_END, EMBED_ERR, embedErrorText, embedGate, embedStatusText } from "../src/loginText.ts";

const read = (p: string) => readFileSync(new URL(`../${p}`, import.meta.url), "utf8");
const rustEmbed = read("src-tauri/src/embed/mod.rs");

function rustList(name: string): string[] {
  const m = new RegExp(`pub const ${name}: \\[&str; \\d+\\] = \\[([^\\]]*)\\];`).exec(rustEmbed);
  assert.ok(m, `embed/mod.rs 의 ${name}`);
  return [...m[1].matchAll(/"([^"]+)"/g)].map((x) => x[1]);
}

test("Rust 오류 코드·끝 화면 이유마다 문구가 있다(빠짐도 남는 것도 없음)", () => {
  assert.deepEqual(Object.keys(EMBED_ERR).sort(), rustList("ERROR_CODES").sort());
  assert.deepEqual(Object.keys(EMBED_END).sort(), rustList("END_REASONS").sort());
  assert.equal(embedErrorText("SOMETHING_NEW"), EMBED_ERR.HTTP);
});

test("앱과 같은 말투(…합니다 · …하세요)", () => {
  for (const [k, v] of [...Object.entries(EMBED_ERR), ...Object.entries(EMBED_END)]) {
    assert.match(v, /(니다|세요)\.$/, `${k}: ${v}`);
  }
  for (const k of ["intro", "openNote", "needLogin", "notReady", "waitLogin", "boundary"] as const) {
    assert.match(EMBED[k], /(니다|세요)\.$|\)\.$/, k);
  }
});

test("로그인한 상태에서만 켜진다 — 그 밖은 꺼지고 안내 한 줄", () => {
  const signedIn = {
    state: "signed_in" as const,
    account: { name: null, email: null },
    plan: null,
    expires: null,
    store_location: "file" as const,
    offline: false,
    refresh_stuck: false,
    link_mismatch: false,
  };
  assert.deepEqual(embedGate(signedIn), { enabled: true, note: null });
  assert.deepEqual(embedGate({ ...signedIn, offline: true }), { enabled: true, note: null }, "오프라인이어도 누를 수는 있다(오류는 Rust 가 알린다)");
  assert.deepEqual(embedGate({ state: "unavailable" }), { enabled: false, note: EMBED.notReady });
  assert.deepEqual(embedGate({ state: "signed_out", reason: null }), { enabled: false, note: EMBED.needLogin });
  assert.deepEqual(embedGate({ state: "signed_out", reason: "revoked" }), { enabled: false, note: EMBED.needLogin });
  assert.deepEqual(embedGate({ state: "error", code: "NET" }), { enabled: false, note: EMBED.needLogin });
  assert.deepEqual(embedGate({ state: "signing_in", silent: true, until_ms: null }), { enabled: false, note: EMBED.waitLogin });
  assert.deepEqual(embedGate(null), { enabled: false, note: null });
  assert.ok(EMBED.notReady.includes("데스크톱 로그인이 열리면"));
});

test("이 플랫폼에서 쓸 수 없으면(unavailable — 지금은 macOS 만) 로그인과 상관없이 꺼지고 그 안내가 먼저", () => {
  const signedIn = {
    state: "signed_in" as const,
    account: { name: null, email: null },
    plan: null,
    expires: null,
    store_location: "file" as const,
    offline: false,
    refresh_stuck: false,
    link_mismatch: false,
  };
  const off = { state: "unavailable" as const };
  assert.deepEqual(embedGate(signedIn, off), { enabled: false, note: EMBED.platformSoon });
  assert.deepEqual(embedGate({ state: "signed_out", reason: null }, off), { enabled: false, note: EMBED.platformSoon });
  assert.deepEqual(embedGate(null, off), { enabled: false, note: EMBED.platformSoon });
  assert.deepEqual(embedGate(signedIn, { state: "closed" }), { enabled: true, note: null }, "쓸 수 있으면 예전과 같다");
  assert.equal(embedStatusText(off), EMBED.platformSoon);
  assert.ok(EMBED.platformSoon.includes("Windows 에서는 곧 지원됩니다"));
  assert.match(EMBED.platformSoon, /니다\.$/);
});

test("플랫폼 판정이 Rust 와 같다 — Rust 의 Unavailable 상태·판정 함수 · 화면이 단추를 끈다", () => {
  assert.match(rustEmbed, /pub enum EmbedState \{[\s\S]*?\n\s+Unavailable,/, "Rust EmbedState 에 Unavailable(serde snake_case → unavailable)");
  assert.match(rustEmbed, /#\[serde\(tag = "state", rename_all = "snake_case"\)\]/);
  assert.match(rustEmbed, /pub fn supported_on\(os: &str\) -> bool \{\s*os == "macos"\s*\}/, "지금은 macOS 만");
  assert.match(rustEmbed, /#\[cfg\(target_os = "windows"\)\]\s*pub const BUILD_ALLOWS: bool = false;/, "Windows 빌드는 컴파일 시점에 끔");
  assert.ok(read("src/api.ts").includes('| { state: "unavailable" }'), "api.ts EmbedState");
  const ui = read("src/components/EmbedButton.tsx");
  assert.ok(ui.includes("embedGate(login, st)"), "메인 진입점·안내가 코노티 창 상태를 함께 본다");
  assert.ok(ui.includes("disabled={off || opening}"), "설정의 [코노티 열기]도 꺼진다");
});

test("상태 한 줄 — 끝 화면·오류·열림", () => {
  assert.equal(embedStatusText({ state: "open" }), EMBED.openNote);
  assert.equal(embedStatusText({ state: "ended", reason: "logout" }), EMBED_END.logout);
  assert.ok(EMBED_END.logout.includes("코노티 로그인은 그대로입니다"), "웹뷰 안 로그아웃은 PC 로그인을 끝내지 않는다");
  assert.equal(embedStatusText({ state: "error", code: "UNAVAILABLE" }), EMBED_ERR.UNAVAILABLE);
  assert.equal(embedStatusText({ state: "closed" }), null);
  assert.equal(embedStatusText({ state: "opening" }), null);
  assert.equal(embedStatusText(null), null);
});

test("화면·명령·이벤트 이름이 Rust 와 같고, 설정은 로그인된 칸에만 [코노티 열기]", () => {
  const lib = read("src-tauri/src/lib.rs");
  const api = read("src/api.ts");
  for (const c of ["embed_state", "embed_open", "embed_close"]) {
    assert.ok(lib.includes(`embed::${c},`), `lib.rs 에 ${c}`);
    assert.ok(api.includes(`invoke<EmbedState>("${c}")`), `api.ts 에 ${c}`);
  }
  assert.match(rustEmbed, /pub const EVENT: &str = "embed-state";/);
  const ui = read("src/components/EmbedButton.tsx");
  assert.ok(ui.includes('listen<EmbedState>("embed-state"'));
  assert.ok(ui.includes("disabled={!gate.enabled || opening}"), "메인 진입점은 로그인 전 꺼짐");
  assert.ok(ui.includes('data-set-id="login-embed"') && read("src/settingsIndex.ts").includes('id: "login-embed"'));
  const login = read("src/components/LoginSection.tsx");
  assert.equal(login.split("<EmbedRow").length - 1, 1, "설정의 [코노티 열기]는 한 곳");
  const signedIn = login.slice(login.indexOf('} else if (st.state === "signed_in") {'), login.indexOf('} else if (st.state === "unavailable") {'));
  assert.ok(signedIn.includes("<EmbedRow"), "로그인된 상태의 칸에만");
  assert.ok(read("src/components/Sidebar.tsx").includes("<EmbedFootButton"), "메인 화면의 작은 진입점 하나");
});

test("코노티 창(원격)에는 권한이 걸리지 않는다 — 기본 권한은 main 창에만", () => {
  const cap = JSON.parse(read("src-tauri/capabilities/default.json"));
  assert.deepEqual(cap.windows, ["main"]);
  assert.equal(cap.remote, undefined);
  assert.equal(cap.webviews, undefined);
});
