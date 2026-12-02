// 설정 탭(범주) 정의 시험 — `npm test`.
// 1) 5묶음 12범주 — 순서 · 이름 · 묶음 머리 · 탭마다 블록 · 블록 배치(「훅·Codex」를 Claude Code·Codex / 허용 확인 / 위임·사용량으로 나눔)
// 2) 폰 권한 모음 — 폰이 이 PC 에 할 수 있는 일을 정하는 스위치 16개가 「폰 권한」 한 곳에만(기능 카드·폰 연결 절에는 상태 한 줄과 이동만)
// 3) 색인 ↔ 화면 data-set-id 대조 — 화면에만 있고 색인에 없는 항목(검색으로 못 찾는 항목)이 다시 생기지 않게
// 4) 검색 — 새 범주 이름 · 옮긴 항목 · 색인을 채운 항목이 그 범주의 첫 결과로
// 5) 진입점 — 없어진 범주를 기억해 두었으면 「일반」 · "훅 끊김" 줄은 훅 카드로 · [폰] 창은 설정의 폰 권한으로 가는 길
// 6) 입력기(한글 등)가 검색어를 붙들고 있을 때 결과를 누르면 페이지엔 mouseup → mousedown 순서로 오고 click 이 없다 — 늦은 mousedown 을 클릭으로 보는 판정
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import { SETTINGS_BLOCKS, SETTINGS_CATS, SETTINGS_ENTRIES, catLabel, entryCat, validCat } from "../src/settingsIndex.ts";
import { LATE_DOWN_MS, flatHits, lateDownIsClick, searchSettings } from "../src/settingsSearch.ts";

const read = (p: string) => readFileSync(new URL(`../${p}`, import.meta.url), "utf8");
const ORDER = SETTINGS_CATS.map((c) => c.id);
const LABELS = Object.fromEntries(SETTINGS_CATS.map((c) => [c.id, c.label]));
const catOf = (id: string) => SETTINGS_ENTRIES.find((e) => e.id === id)?.cat;
const blocksOf = (cat: string) => SETTINGS_BLOCKS.filter((b) => b.cat === cat).map((b) => b.id);
const first = (q: string) => flatHits(searchSettings(SETTINGS_ENTRIES, q, ORDER, LABELS))[0]?.entry;

/** 폰이 이 PC 에 할 수 있는 일을 정하는 스위치(모든 폰에 함께 걸림) — 폰 답 받기 3 · 허용 확인·명령 7 · 위임 2 · 원격 접속 4 */
const PHONE_PERM = [
  "phone-paused",
  "phone-confirm",
  "phone-bg-resume",
  "prompts-phone",
  "prompts-always-phone",
  "prompts-cmd-phone",
  "prompts-cmd-clear",
  "prompts-ctl-phone",
  "prompts-ctl-phone-confirm",
  "phone-qr-confirm",
  "image-phone",
  "delegate-phone",
  "phone-remote-account",
  "phone-remote-link",
  "phone-p2p",
  "phone-remote-notify",
];

test("범주 — 5묶음 12범주 순서와 이름", () => {
  assert.deepEqual(ORDER, ["general", "agents", "permit", "delegate", "skills", "phone", "phoneperm", "login", "history", "schedule", "ai", "about"]);
  assert.equal(new Set(ORDER).size, ORDER.length);
  assert.deepEqual(
    Object.fromEntries(SETTINGS_CATS.map((c) => [c.id, c.label])),
    {
      general: "일반",
      agents: "Claude Code·Codex",
      permit: "허용 확인",
      delegate: "위임·사용량",
      skills: "스킬",
      phone: "폰 연결", // 폰 앱·웹이 "설정 → 폰 연결"로 가리킨다 — 이름을 바꾸지 않는다
      phoneperm: "폰 권한",
      login: "계정",
      history: "기록·정리",
      schedule: "예약 전송",
      ai: "AI 요약·검색",
      about: "정보·데이터",
    },
  );
  assert.equal(catLabel("skills"), "스킬");
  // 묶음은 이어서 둔다(머리가 한 번씩만 나온다)
  const groups: [string, string[]][] = [];
  for (const c of SETTINGS_CATS) {
    const last = groups[groups.length - 1];
    if (last && last[0] === c.group) last[1].push(c.id);
    else groups.push([c.group, [c.id]]);
  }
  assert.deepEqual(groups, [
    ["기본", ["general"]],
    ["AI 세션", ["agents", "permit", "delegate", "skills"]],
    ["폰·계정", ["phone", "phoneperm", "login"]],
    ["기록", ["history", "schedule", "ai"]],
    ["정보", ["about"]],
  ]);
  assert.ok(!SETTINGS_CATS.find((c) => c.id === "agents")?.desc.includes("스킬"), "Claude Code·Codex 설명에 스킬이 남지 않는다");
});

test("탭마다 블록이 있고 블록은 정의된 탭에만 · 항목 id 는 겹치지 않는다", () => {
  for (const c of ORDER) assert.ok(SETTINGS_BLOCKS.some((b) => b.cat === c), `빈 탭 ${c}`);
  for (const b of SETTINGS_BLOCKS) assert.ok(ORDER.includes(b.cat), `모르는 탭 ${b.cat}`);
  const ids = SETTINGS_ENTRIES.map((e) => e.id);
  assert.equal(new Set(ids).size, ids.length, "항목 id 중복");
});

test("블록 배치 — 범주마다 카드 순서", () => {
  assert.deepEqual(blocksOf("general"), ["notify", "autostart", "theme", "terminal-app", "update"]);
  assert.deepEqual(blocksOf("agents"), ["hooks", "codex", "prompts-ctl-live", "cli", "prompts-permit-auto"]);
  assert.deepEqual(blocksOf("permit"), ["prompts", "prompts-always"]);
  assert.deepEqual(blocksOf("delegate"), ["image", "delegate", "usage"]);
  assert.deepEqual(blocksOf("skills"), ["skills"]);
  assert.deepEqual(blocksOf("phone"), ["phone"]);
  assert.deepEqual(blocksOf("phoneperm"), ["phoneperm-reply", "phoneperm-prompts", "phoneperm-delegate", "phone-remote"]);
  assert.deepEqual(blocksOf("login"), ["login", "account"], "코노티 로그인과 PC 연결은 「계정」에 나란히");
  assert.deepEqual(blocksOf("history"), ["collect", "clear", "session-tidy", "tags"], "「태그」 범주는 없어지고 카드는 기록·정리로");
  assert.deepEqual(blocksOf("schedule"), ["sched"]);
  assert.deepEqual(blocksOf("ai"), ["history", "digest"]);
  assert.deepEqual(blocksOf("about"), ["about-version", "about-data"]);
  // 허용 확인 카드에서 떼어 낸 것 — PC 쪽 대기·하위 에이전트만 남는다
  for (const id of ["prompts-status", "prompts-agent-first", "prompts-wait", "prompts-wait-manual", "prompts-away"]) assert.equal(catOf(id), "permit", id);
  for (const id of ["prompts-ide-ext", "cli-follow", "cli-codex-model", "hooks-permit-note"]) assert.equal(catOf(id), "agents", id);
  for (const id of ["image-auto", "image-limits", "delegate-auto", "delegate-limits", "usage-phone"]) assert.equal(catOf(id), "delegate", id);
  // 폰 앱이 "폰 연결 → 새 기기 연결" 로 가리키는 항목은 폰 연결에 남는다
  for (const id of ["phone-pair", "phone-pair-remote", "phone-devices", "phone-options", "phone-voice", "phone-channel", "phone-replies"]) assert.equal(catOf(id), "phone", id);
  for (const id of ["account-link", "account-alerts", "login-status", "login-embed"]) assert.equal(catOf(id), "login", id);
});

test("폰 권한 모음 — 16개가 「폰 권한」에만 있고, 다른 카드에는 상태 한 줄과 이동만", () => {
  for (const id of PHONE_PERM) assert.equal(catOf(id), "phoneperm", id);
  assert.equal(SETTINGS_ENTRIES.filter((e) => e.cat === "phoneperm" && !e.id.startsWith("phoneperm-") && e.id !== "phone-remote").length, PHONE_PERM.length);
  const ui = read("src/components/Settings.tsx");
  // 폰 연결 절(설정 · [폰] 창이 같이 쓴다)에는 폰 권한 스위치가 없다
  const ps = ui.indexOf("export function PhoneSection(");
  const phone = ui.slice(ps, ui.indexOf("\n}\n", ps));
  for (const k of ['"paused"', '"confirm"', '"bg_resume"', '"account"', '"link"', '"p2p"', '"qr_perm_confirm"', '"notify"']) assert.ok(!phone.includes(`flag(${k}`) && !phone.includes(`set(${k}`), `폰 연결 절에 ${k}`);
  assert.ok(phone.includes('flag("push"') && phone.includes('flag("voice"') && phone.includes('flag("voice_auto"'), "폰 연결 절에 남는 것");
  assert.ok(phone.includes("폰 권한 설정…") && phone.includes('to="phone-remote"') && phone.includes('to="account"'), "폰 연결 절의 이동 길");
  // 옮긴 스위치는 같은 키·같은 호출로 폰 권한 카드에
  for (const k of ["paused", "confirm", "bg_resume", "account", "link", "p2p", "qr_perm_confirm"]) assert.ok(ui.includes(`a.flag("${k}"`) || ui.includes(`permAct.flag("${k}"`), k);
  assert.ok(ui.includes('a.relaySet("notify"'));
  /** BLOCK_VIEW 의 그 블록이 시작하는 곳(따옴표 있는 키 · 없는 키) */
  const at = (name: string) => {
    const i = ui.indexOf(`    "${name}": () =>`);
    const j = i >= 0 ? i : ui.indexOf(`    ${name}: () =>`);
    assert.ok(j >= 0, `BLOCK_VIEW 에 ${name}`);
    return j;
  };
  const permPrompts = ui.slice(at("phoneperm-prompts"), at("phoneperm-delegate"));
  for (const k of ["prompt_phone", "cmd_phone", "cmd_phone_clear", "ctl_phone", "ctl_phone_confirm"]) {
    assert.ok(permPrompts.includes(`setNum("${k}"`), `폰 권한 › 허용 확인·명령에 ${k}`);
    assert.equal(ui.split(`setNum("${k}"`).length - 1, 1, `${k} 스위치는 한 곳`);
  }
  assert.ok(permPrompts.includes("<AlwaysPhones"), "폰별 항상 허용 범위");
  // 이미지·작업 위임 카드에는 폰 허용 스위치가 없고 상태 한 줄만
  const is = ui.indexOf("function ImageSection(");
  const image = ui.slice(is, ui.indexOf("\n}\n", is));
  assert.ok(!image.includes("image_phone") && image.includes("<PermLine"));
  const dlg = read("src/components/DelegateSettings.tsx");
  assert.ok(!dlg.includes("delegate_phone") && dlg.includes("<PermLine"));
  assert.ok(ui.includes('api.setSetting("image_phone"') && ui.includes('api.setSetting("delegate_phone"'), "같은 설정 키");
  // 허용 확인 카드(PC 쪽)에는 폰 상태 한 줄과 이동
  const permit = ui.slice(at("prompts"), at("prompts-always"));
  assert.ok(!permit.includes("setNum(\"prompt_phone\"") && permit.includes('to="phoneperm-prompts"'));
});

test("색인 ↔ 화면 data-set-id — 화면의 항목은 모두 검색되고, 색인의 하위 항목은 화면에 있다", () => {
  const dir = new URL("../src/components/", import.meta.url);
  const screen = new Set<string>();
  for (const f of readdirSync(dir).filter((n) => n.endsWith(".tsx"))) {
    const src = readFileSync(new URL(f, dir), "utf8");
    for (const m of src.matchAll(/data-set-id=(?:"([^"]+)"|\{([^}]+)\})/g)) {
      if (m[1] !== undefined) {
        if (!m[1].includes("$")) screen.add(m[1]);
      } else for (const s of m[2].matchAll(/"([^"]+)"/g)) screen.add(s[1]);
    }
    // 하루 호출 한도 칸은 id 를 받아 data-set-id 로 단다
    for (const m of src.matchAll(/<DailyCap[\s\S]*?\bid="([^"]+)"/g)) screen.add(m[1]);
  }
  const index = new Set(SETTINGS_ENTRIES.map((e) => e.id));
  const blocks = new Set<string>(SETTINGS_BLOCKS.map((b) => b.id));
  for (const id of screen) assert.ok(index.has(id), `화면에만 있는 항목(색인에 없음): ${id}`);
  for (const e of SETTINGS_ENTRIES) if (!blocks.has(e.id)) assert.ok(screen.has(e.id), `색인에만 있는 항목(화면에 없음): ${e.id}`);
  // 예전에 빠져 있던 9개
  for (const id of ["image-phone", "cli-follow", "cli-seen", "cli-claude-mode", "cli-claude-model", "cli-codex-sandbox", "cli-codex-model", "hooks-permit-note", "login-status"]) assert.ok(index.has(id), id);
});

test("검색 — 새 범주 이름 · 옮긴 항목 · 채운 항목이 그 범주로", () => {
  assert.equal(first("스킬")?.id, "skills");
  assert.equal(first("skill")?.cat, "skills");
  assert.equal(first("폰 권한")?.cat, "phoneperm");
  assert.equal(first("원격으로 새 기기 들이기")?.id, "phone-remote-link");
  assert.equal(first("폰 답 받기 모두 멈춤")?.id, "phone-paused");
  assert.equal(first("태그")?.id, "tags");
  assert.equal(catOf("tags"), "history");
  assert.equal(first("IDE 확장")?.id, "prompts-ide-ext");
  assert.equal(first("Codex 샌드박스 덮어쓰기")?.id, "cli-codex-sandbox");
  assert.equal(first("코노티 계정")?.cat, "login");
  assert.equal(first("구독 사용량")?.cat, "delegate");
  assert.equal(first("하위 에이전트")?.cat, "permit");
});

test("진입점 — 없어진 범주는 「일반」 · 훅 끊김 줄은 훅 카드로 · [폰] 창은 폰 권한으로", () => {
  assert.equal(validCat("tags"), "general", "옛 「태그」 범주를 기억해 두었으면 일반");
  assert.equal(validCat(null), "general");
  assert.equal(validCat("phoneperm"), "phoneperm");
  assert.equal(entryCat("phoneperm-reply"), "phoneperm");
  assert.equal(entryCat("account"), "login");
  assert.equal(entryCat("없는 항목"), undefined);
  const app = read("src/App.tsx");
  // 사이드바(memo)에는 늘 같은 함수로 넘긴다(useCallback) — 인라인 화살표면 앱의 다른 상태가 바뀔 때마다 목록을 다시 그린다
  assert.ok(/const openHooks = useCallback\(\(\) => \{[\s\S]*?setSettingsJump\("hooks"\);[\s\S]*?setSettings\("agents"\);/.test(app), "훅 끊김 줄 → hooks");
  assert.ok(app.includes("onHooks={openHooks}"), "사이드바에 같은 함수로");
  assert.ok(read("src/components/Sidebar.tsx").includes('className="hook-warn" onClick={p.onHooks ?? p.onSettings}'));
  assert.ok(app.includes("setSettings(entryCat(id) ?? true);"), "[폰] 창의 이동 → 그 항목의 범주");
  assert.ok(read("src/components/PhoneDialog.tsx").includes("<PhoneSection toast={toast} autoOffer onGo={onGo} />"));
  // 띠의 [자동 처리 보기] → 위임·사용량의 항상 허용
  assert.ok(/setSettingsJump\("image-auto"\);\s*setSettings\("delegate"\);/.test(app));
  assert.ok(/setSettingsJump\("delegate-auto"\);\s*setSettings\("delegate"\);/.test(app));
});

test("화면 — 새 탭 아이콘 · 묶음 머리 · 스킬 블록 · 결과 줄의 두 이동 경로", () => {
  const ui = read("src/components/Settings.tsx");
  assert.match(ui, /\n {2}skills: Sparkles,\n/);
  for (const c of ["permit", "delegate", "phoneperm"]) assert.match(ui, new RegExp(`\\n {2}${c}: [A-Z][A-Za-z]+,\\n`), c);
  assert.ok(ui.includes('className="set-tab-group" aria-hidden="true"'), "묶음 머리는 누르는 칸이 아니다");
  assert.ok(ui.includes("skills: () => <SkillsSection toast={toast} />"));
  assert.ok(ui.includes("onClick={() => goTo(h.entry)}"), "보통 클릭");
  // 늦은 mousedown: 같은 줄에서 mouseup(앞서 mousedown 없음) 뒤 곧바로 온 mousedown 이면 이동 · 보통 클릭은 onClick 만
  assert.ok(ui.includes("if (p.up?.i === i && lateDownIsClick(p.up.at, Date.now())) {"));
  assert.ok(ui.includes("press.current = { down: null, up: p.down === i ? null : { i, at: Date.now() } };"));
  assert.ok(!ui.includes("ImeDebug"), "임시 진단이 남지 않는다");
  // 다른 설정이 관리하는 카드 안내는 탭 이름까지 말한다(스킬이 따로 떨어졌으므로 "위"가 아니다)
  const pack = read("src/skillPack.ts");
  assert.ok(pack.includes('\\"Claude Code·Codex\\" 탭의 \\"Claude Code 훅\\"'));
  assert.ok(pack.includes('\\"위임·사용량\\" 탭의 \\"이미지 위임\\"'));
  // 옛 범주 이름이 화면 문구에 남지 않는다(지난 기록·문서는 따로)
  for (const f of ["src/skillPack.ts", "src/remoteText.ts", "src/sessionCtl.ts", "src/components/Sidebar.tsx", "src/components/SessionTidyDialog.tsx", "src/components/PermitOfferBar.tsx", "src/loginText.ts"]) {
    const src = read(f);
    for (const old of ["훅·Codex", "기록·/clear", "이력 검색(AI)", "설정 → 코노티 로그인", "설정 → 허용 확인에서"]) assert.ok(!src.includes(old), `${f}: ${old}`);
  }
});

test("늦은 mousedown 판정 — 같은 줄의 mouseup 이 방금 있었을 때만", () => {
  assert.equal(lateDownIsClick(null, 1000), false, "앞선 mouseup 없음 — 보통 누르기 시작");
  assert.equal(lateDownIsClick(1000, 1001), true, "실측: mouseup 뒤 1ms 에 mousedown");
  assert.equal(lateDownIsClick(1000, 1000 + LATE_DOWN_MS - 1), true);
  assert.equal(lateDownIsClick(1000, 1000 + LATE_DOWN_MS), false, "오래전 mouseup — 새 누르기");
  assert.equal(lateDownIsClick(5000, 4000), false, "시계가 거꾸로면 아님");
});
