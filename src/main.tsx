import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import { ErrorBoundary } from "./components/ErrorBoundary";
import { invoke } from "@tauri-apps/api/core";
import { announceMainReady, hiddenSafeFrame, onFirstPaint } from "./mainReady";
import "./theme/dark.css";
import { startTheme } from "./theme/useTheme";

if (/Mac/.test(navigator.userAgent)) document.documentElement.classList.add("mac");
// 화면 테마 — 첫 그림 전 값은 public/theme-boot.js 가 이미 걸었다. 여기서 다시 걸고 시스템 테마 바뀜을 듣는다
startTheme();

/** 첫 그림을 마치면 숨겨 만든 메인 창을 보인다 — 앱이 오류 화면으로 떨어져도 경계 밖이라 알림은 간다 */
function MainReady() {
  React.useEffect(
    () => onFirstPaint(() => announceMainReady(invoke), hiddenSafeFrame(requestAnimationFrame, (cb, ms) => setTimeout(cb, ms))),
    [],
  );
  return null;
}

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    {/* 마지막 그물 — 칸별 경계(사이드바·대화·문서·카드·창)를 빠져나온 렌더 오류도 하얀 화면 대신 안내와 [다시 시도] */}
    <ErrorBoundary where="app" kind="screen">
      <App />
    </ErrorBoundary>
    <MainReady />
  </React.StrictMode>,
);
