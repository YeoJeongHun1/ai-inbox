import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
// @ts-expect-error type error without @types/node package
import process from "node:process";
const host = process.env.TAURI_DEV_HOST;
// 개발 서버 선택 화면 — 내부 시험 빌드(`scripts/build-app.sh --dev-server` 가 AI_INBOX_DEV_SERVER=1 과 cargo 기능 dev-server 를 함께 켠다)에만.
// 기본(공개 릴리스) 빌드는 false 로 굳어 그 화면 코드·문구가 묶음에서 빠진다(`scripts/assert-no-dev.py` 가 dist 에서 확인)
const devServer = process.env.AI_INBOX_DEV_SERVER === "1";

// https://vite.dev/config/
export default defineConfig(() => ({
  plugins: [react()],
  define: {
    __DEV_SERVER__: JSON.stringify(devServer),
  },

  // Vite options tailored for Tauri development and only applied in `tauri dev` or `tauri build`
  //
  // 1. prevent Vite from obscuring rust errors
  clearScreen: false,
  // 2. tauri expects a fixed port, fail if that port is not available
  server: {
    port: 1420,
    strictPort: true,
    host: host || false,
    hmr: host
      ? {
          protocol: "ws",
          host,
          port: 1421,
        }
      : undefined,
    watch: {
      // 3. tell Vite to ignore watching `src-tauri`
      ignored: ["**/src-tauri/**"],
    },
  },
}));
