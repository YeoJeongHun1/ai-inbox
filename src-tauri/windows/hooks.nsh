; Conoti AI — Windows 설치기 훅(tauri NSIS 템플릿이 !include 한다 — tauri.conf.json bundle.windows.nsis.installerHooks). 개명 이행 M8.
;
; 0.11 이하는 제품 이름 "AI Inbox" 로 설치됐다: %LOCALAPPDATA%\AI Inbox\ai-inbox.exe · 프로그램 목록 키 HKCU\...\Uninstall\AI Inbox ·
; 설치 기록 HKCU\Software\yeojeonghun\AI Inbox(게시자 = identifier 의 둘째 마디) · 시작 메뉴/바탕화면 "AI Inbox.lnk".
; 제품 이름이 바뀐 판으로 업데이트하면 템플릿은 새 폴더(%LOCALAPPDATA%\Conoti AI)에 따로 설치하고, 업데이트 모드라 바로가기도 만들지 않는다
; → 설치가 끝난 직후(POSTINSTALL) 옛 설치를 정리한다:
;   1) 옛 바로가기가 옛 실행 파일을 가리키고 있었으면 새 이름 바로가기(AUMID 포함 — 알림 이름)를 만들고 옛 것을 지운다
;   2) 옛 제거기를 /S /UPDATE 로 돌린다 — 업데이트 모드라 앱 데이터·자동 시작 Run 값·바로가기는 지우지 않고, 옛 실행 파일과 프로그램 목록 항목만
;   3) 제거기가 성공(종료 코드 0)했을 때만 남은 제거기·빈 폴더·옛 설치 기록 키를 지운다. 실패하면 옛 설치를 그대로 두고 직접 제거하라고 알린다
; 조건: 옛 프로그램 목록 키의 게시자가 옛 값이고, 그 설치 폴더에 우리 실행 파일이 있고, 새 설치 폴더와 다를 때만(남의 "AI Inbox" 보호).
; **데이터 폴더(%LOCALAPPDATA%\com.yeojeonghun.ai-inbox)는 옛 판과 같이 쓴다 — 여기서 절대 지우지 않는다.**
; 4) 끝으로 훅 경로(M2)를 바로 옮긴다 — 새 실행 파일의 `repoint-hooks`(settings.json 의 우리 훅 가운데 사라진 실행 파일·옛 이름 설치를
;    가리키는 줄의 경로만 바꾸고, 줄을 더하지 않는다). 앱이 다시 뜨지 않는 설치(/S 만 · 마법사 끝에서 실행을 끔)에서도 훅이 끊기지 않게.
;    실패해도 설치는 계속하고 앱 첫 실행이 같은 함수로 다시 본다. 옛 설치가 없을 때도 돈다(바꿀 것이 없으면 아무것도 쓰지 않는다).
; 자동 시작 Run 값·채널 등록 안내는 앱 첫 실행이 옮긴다(src-tauri/src/rename.rs M1·M3 — 훅 M2 도 다시 본다).
; 제거(NSIS_HOOK_PREUNINSTALL, 0.12.1)는 사용자가 연 제거에서만 settings.json 의 우리 훅 줄을 뺀다 — 아래 매크로의 설명.
;
; 이 파일은 템플릿의 PRODUCTNAME 등 정의보다 먼저 읽힌다 — 함수를 만들지 말고 매크로 안에서만 그 값을 쓴다(매크로는 설치 구역 안에서 펼쳐진다).
; 템플릿 매크로 IsShortcutTarget·SetLnkAppUserModelId 는 $0~$5 를 쓰므로 여기 상태는 $R 레지스터에 둔다.

!define CONOTI_LEGACY_PRODUCTNAME "AI Inbox"
!define CONOTI_LEGACY_MANUFACTURER "yeojeonghun"
!define CONOTI_LEGACY_UNINSTKEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\AI Inbox"
!define CONOTI_LEGACY_MANUPRODUCTKEY "Software\yeojeonghun\AI Inbox"

!macro NSIS_HOOK_POSTINSTALL
  Push $R0
  Push $R1
  Push $R2
  Push $R3
  ReadRegStr $R0 HKCU "${CONOTI_LEGACY_UNINSTKEY}" "Publisher"
  ReadRegStr $R1 HKCU "${CONOTI_LEGACY_UNINSTKEY}" "InstallLocation"
  ${If} $R0 == "${CONOTI_LEGACY_MANUFACTURER}"
  ${AndIf} $R1 != ""
    ; InstallLocation 은 따옴표로 감싸 저장된다 — "C:\...\AI Inbox"
    StrCpy $R2 $R1 1
    ${If} $R2 == '"'
      StrCpy $R1 $R1 "" 1
      StrCpy $R1 $R1 -1
    ${EndIf}
    ${If} $R1 != $INSTDIR
    ${AndIf} ${FileExists} "$R1\${MAINBINARYNAME}.exe"
      DetailPrint "Conoti AI: migrating the previous install ($R1)"
      ; 1) 시작 메뉴 바로가기
      !insertmacro IsShortcutTarget "$SMPROGRAMS\${CONOTI_LEGACY_PRODUCTNAME}.lnk" "$R1\${MAINBINARYNAME}.exe"
      Pop $R2
      ${If} $R2 = 1
        ${IfNot} ${FileExists} "$SMPROGRAMS\${PRODUCTNAME}.lnk"
          CreateShortcut "$SMPROGRAMS\${PRODUCTNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
          !insertmacro SetLnkAppUserModelId "$SMPROGRAMS\${PRODUCTNAME}.lnk"
        ${EndIf}
        !insertmacro UnpinShortcut "$SMPROGRAMS\${CONOTI_LEGACY_PRODUCTNAME}.lnk"
        Delete "$SMPROGRAMS\${CONOTI_LEGACY_PRODUCTNAME}.lnk"
      ${EndIf}
      ; 1) 바탕화면 바로가기
      !insertmacro IsShortcutTarget "$DESKTOP\${CONOTI_LEGACY_PRODUCTNAME}.lnk" "$R1\${MAINBINARYNAME}.exe"
      Pop $R2
      ${If} $R2 = 1
        ${IfNot} ${FileExists} "$DESKTOP\${PRODUCTNAME}.lnk"
          CreateShortcut "$DESKTOP\${PRODUCTNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
          !insertmacro SetLnkAppUserModelId "$DESKTOP\${PRODUCTNAME}.lnk"
        ${EndIf}
        !insertmacro UnpinShortcut "$DESKTOP\${CONOTI_LEGACY_PRODUCTNAME}.lnk"
        Delete "$DESKTOP\${CONOTI_LEGACY_PRODUCTNAME}.lnk"
      ${EndIf}
      ; 2) 옛 제거기 — 업데이트 모드(/UPDATE)·조용히(/S)·제자리(_?=, 끝날 때까지 기다린다). 앱 데이터는 지우지 않는다.
      ;    종료 코드가 0 이 아니거나 실행조차 못 하면(실행 중인 옛 프로세스를 못 끔 등) 옛 설치를 그대로 두고(제거기·폴더·설치 기록 —
      ;    프로그램 목록에서 사용자가 지울 수 있게) 알린 뒤 계속한다. 남은 옛 실행 파일은 훅 이전을 막지 않는다(앱 첫 실행의 M2 — install.rs legacy_sibling_on)
      StrCpy $R3 0
      ${If} ${FileExists} "$R1\uninstall.exe"
        ClearErrors
        ExecWait '"$R1\uninstall.exe" /S /UPDATE _?=$R1' $R3
        ${If} ${Errors}
          StrCpy $R3 "error"
        ${EndIf}
      ${EndIf}
      ${If} $R3 == 0
        ${If} ${FileExists} "$R1\uninstall.exe"
          Delete "$R1\uninstall.exe"
        ${EndIf}
        ; 3) 빈 폴더(비었을 때만)·옛 설치 기록
        RMDir "$R1"
        DeleteRegKey HKCU "${CONOTI_LEGACY_MANUPRODUCTKEY}"
        DeleteRegKey /ifempty HKCU "Software\${CONOTI_LEGACY_MANUFACTURER}"
      ${Else}
        DetailPrint "Conoti AI: the previous uninstaller failed ($R3) - keeping $R1"
        MessageBox MB_OK|MB_ICONEXCLAMATION "이전 이름(${CONOTI_LEGACY_PRODUCTNAME})의 설치를 정리하지 못했습니다(실행 중인 프로그램 등). Conoti AI 설치는 끝났습니다.$\r$\n$\r$\nWindows 설정 → 앱 → 설치된 앱에서 '${CONOTI_LEGACY_PRODUCTNAME}' 을 직접 제거하세요. 이때 '앱 데이터 삭제'는 고르지 마세요 — Conoti AI 와 같은 데이터를 씁니다." /SD IDOK
      ${EndIf}
    ${EndIf}
  ${EndIf}
  ; 4) 훅 경로(M2) — 종료 코드는 보지 않는다(실패해도 앱 첫 실행이 다시 본다)
  ClearErrors
  ExecWait '"$INSTDIR\${MAINBINARYNAME}.exe" repoint-hooks' $R3
  ClearErrors
  Pop $R3
  Pop $R2
  Pop $R1
  Pop $R0
!macroend

; 제거 때 Claude Code 설정(settings.json)의 우리 훅 줄 정리(0.12.1) — **사용자가 연 제거에서만** 한다. 업데이트·재설치에서 지우면
; 훅이 소리 없이 사라지므로(앱은 다시 걸지 않는다) 셋을 모두 볼 때만:
;   1) 업데이트 모드가 아니다(`/UPDATE` — 업데이터는 설치기에 늘 붙이고, 그때 설치기는 제거기를 부르지 않는다 · 위 옛 이름 정리도 붙인다).
;   2) 제거기 옆($EXEDIR)에 우리 실행 파일이 없다 — 설치기가 업그레이드·재설치 중에 부르는 제거기(마법사의 "먼저 제거" · `/P` 로 같은 판 다시
;      설치 — 템플릿 PageLeaveReinstall 의 reinst_uninstall)는 **늘** `_?=<설치 폴더>` 를 붙여 부르고, NSIS 는 그때 제거기를 설치 폴더 안에서
;      그대로 돌린다($EXEDIR = 설치 폴더 — 실행 파일이 있다). 사용자가 연 제거(설정 → 앱 · 제어판 · `uninstall.exe` · `uninstall.exe /S`)는
;      `_?=` 가 없어 NSIS 가 제거기를 %TEMP% 아래로 복사해 거기서 다시 띄운다($EXEDIR = 임시 폴더). 사용자가 `_?=` 를 직접 붙인 제거만
;      설치기 쪽으로 보여 훅을 남긴다(안전한 쪽 — 앱 설정 → 훅 → 제거로 뺄 수 있다). 마법사의 같은 판 "제거"를 고른 경우도 그렇다.
;   3) 설치 폴더에 실행 파일이 아직 있다(그것으로 부른다 — 이 매크로는 파일을 지우기 전에 돈다).
; 템플릿보다 먼저 실행 중인 앱을 끝낸다(같은 매크로 — 마법사에서 끝내기를 거절하면 제거가 멈추고 훅도 그대로).
; `uninstall-own-hooks`: 이 설치본·이미 쓸 수 없는 실행 파일을 가리키는 우리 줄과(우리 줄이 하나도 안 남으면) 첨부 읽기 허용 규칙만 뺀다 —
; 다른 도구의 훅·다른 위치의 살아 있는 사본 줄은 그대로, 백업·원자적 쓰기는 앱과 같다(src-tauri/src/install.rs uninstall_own).
; 종료 코드는 보지 않는다 — 실패해도 제거는 계속한다.
!macro NSIS_HOOK_PREUNINSTALL
  Push $0
  Push $R0
  Push $R1
  Push $R2
  Push $R3
  ${If} $UpdateMode <> 1
  ${AndIfNot} ${FileExists} "$EXEDIR\${MAINBINARYNAME}.exe"
  ${AndIf} ${FileExists} "$INSTDIR\${MAINBINARYNAME}.exe"
    !insertmacro CheckIfAppIsRunning "${MAINBINARYNAME}.exe" "${PRODUCTNAME}"
    DetailPrint "Conoti AI: removing its Claude Code hooks"
    ClearErrors
    ExecWait '"$INSTDIR\${MAINBINARYNAME}.exe" uninstall-own-hooks' $R0
    ClearErrors
  ${EndIf}
  Pop $R3
  Pop $R2
  Pop $R1
  Pop $R0
  Pop $0
!macroend
