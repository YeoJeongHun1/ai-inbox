// 운영 빌드는 개발 서버를 고를 수 없다 — 화면 묶음을 실제로 두 번 만들어(빌드 상수 __DEV_SERVER__ 끔·켬) 설정 화면의 서버 칸을 본다. `npm test`
// 공개 릴리스 묶음에는 개발 서버 선택지·주소·문구가 아예 없어야 하고(코드가 빠진다), 내부 시험 빌드 묶음에만 있다.
import { test } from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, readdirSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = fileURLToPath(new URL("..", import.meta.url));
const relay = readFileSync(join(ROOT, "src-tauri/src/relay/mod.rs"), "utf8");
const DEV_HOST = /pub const DEV_HOST: &str = "([^"]+)";/.exec(relay)?.[1] ?? "";

function bundle(devServer: boolean): string {
  const out = mkdtempSync(join(tmpdir(), "conoti-ai-dist-"));
  try {
    const env: Record<string, string | undefined> = { ...process.env, AI_INBOX_DEV_SERVER: devServer ? "1" : undefined };
    if (!devServer) delete env.AI_INBOX_DEV_SERVER;
    const r = spawnSync(process.execPath, [join(ROOT, "node_modules/vite/bin/vite.js"), "build", "--outDir", out, "--emptyOutDir", "--logLevel", "error"], {
      cwd: ROOT,
      env,
      encoding: "utf8",
    });
    assert.equal(r.status, 0, r.stderr);
    const dir = join(out, "assets");
    return readdirSync(dir)
      .filter((f) => /\.(js|css)$/.test(f))
      .map((f) => readFileSync(join(dir, f), "utf8"))
      .join("\n");
  } finally {
    rmSync(out, { recursive: true, force: true });
  }
}

test("공개 릴리스 묶음: 서버 칸은 운영 하나뿐 — 개발 서버 선택지·주소·문구가 묶음에 없다", () => {
  assert.ok(DEV_HOST.length > 0, "relay/mod.rs 의 DEV_HOST");
  const js = bundle(false);
  assert.ok(js.includes("코노티 (conoti.app)"), "운영 서버 표시는 있다");
  assert.ok(!js.includes(DEV_HOST), "개발 서버 주소");
  assert.ok(!js.includes("개발 서버"), "개발 서버 문구");
  assert.ok(!/value:`dev`|value:"dev"/.test(js), "개발 서버 선택지");
});

test("내부 시험 빌드 묶음(AI_INBOX_DEV_SERVER=1)에만 서버 선택 칸이 있다 — 끔·켬이 실제로 갈린다", () => {
  const js = bundle(true);
  assert.ok(js.includes(DEV_HOST) && js.includes("개발 서버"), "개발 빌드는 선택지를 그린다");
  assert.ok(/value:`dev`|value:"dev"/.test(js));
});
