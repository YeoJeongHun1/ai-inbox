@echo off
rem Conoti AI session skill wrapper - finds the app executable and passes "session ..." to it.
rem The app fills the two values below when it installs the skill.
setlocal
set "EXE={{EXE}}"
if exist "{{DATA_DIR}}\cli-path" set /p EXE=<"{{DATA_DIR}}\cli-path"
if not exist "%EXE%" set "EXE={{EXE}}"
if not exist "%EXE%" (
  echo {"result":"app_missing"}
  exit /b 0
)
"%EXE%" session %*
