#!/bin/bash
# Conoti AI Windows x64 설치 파일(NSIS)을 맥에서 교차 빌드한다 — 공개 릴리스 구성(cargo-xwin + makensis).
#
# - 소스는 git 커밋(기본 HEAD)을 `git archive` 로 작업 폴더에 풀어서 빌드한다 — 커밋하지 않은 변경이 섞이지 않고,
#   동기화 폴더에 빌드 산출물(수 GB)을 남기지 않는다. 작업 폴더 = $AI_INBOX_WINX_DIR(기본 ~/.cache/ai-inbox-winx, ~/.cache 아래만):
#   src(소스·node_modules) · target · xwin-cache(MSVC CRT·Windows SDK — cargo-xwin 이 처음 한 번 받는다) · out(설치 파일)
# - build-app.sh 공개 빌드와 같은 구성: cargo 기능 없음(dev-server 꺼짐) · 화면 상수·허가증 키 변수 비움 · 경로 바꿔 적기(--remap-path-prefix)
# - 업데이터 서명을 하지 않는다(createUpdaterArtifacts:false — 서명 키를 읽지 않는다). 서명은 scripts/sign-win.sh 가 맥에서 따로
# - MSI 는 맥에서 만들 수 없다(WiX 는 Windows 전용) — 설치 파일은 NSIS `*-setup.exe` 하나
# - 빌드 뒤 scripts/assert-no-dev.py(화면 묶음 dist · ai-inbox.exe)와 scripts/assert-no-paths.py(ai-inbox.exe)로 확인한다 —
#   하나라도 걸리면 설치 파일을 out 에 두지 않고 멈춘다
# - 디스크 여유가 시작 때 10GB 미만이면 시작하지 않고, 빌드 중 8GB 아래로 내려가면 빌드를 멈춘다
#
# 사용: scripts/build-win-xwin.sh [--ref <커밋·태그>] [--dry-run]
#       --dry-run: 정한 값(기능·서명·경로 바꿔 적기·설정)만 찍고 끝낸다 — 아무것도 받거나 쓰지 않는다(시험 src-tauri/tests/release_scripts.rs)
# 필요: rustup 대상 x86_64-pc-windows-msvc · cargo-xwin(cargo install --locked cargo-xwin) · makensis(brew install makensis) ·
#       llvm(brew install llvm — clang-cl·llvm-rc; lld-link·llvm-lib 가 없으면 cargo-xwin 이 rust-lld·llvm-ar 로 잇는다) · node/npm · python3
set -euo pipefail
set +x
umask 022

REF="HEAD"
DRY_RUN=0
while [ $# -gt 0 ]; do
  case "$1" in
    --ref) [ $# -ge 2 ] || { echo "--ref 다음에 커밋·태그" >&2; exit 2; }; REF="$2"; shift 2 ;;
    --dry-run) DRY_RUN=1; shift ;;
    *) echo "모르는 옵션: $1 — 공개 빌드는 옵션 없이(또는 --ref <태그>)" >&2; exit 2 ;;
  esac
done

TARGET_TRIPLE="x86_64-pc-windows-msvc"
# 업데이터 서명 없음 · NSIS 도구(플러그인)는 target 안에 받는다(전역 캐시를 쓰지 않는다)
CONFIG_OVERRIDE='{"bundle":{"createUpdaterArtifacts":false,"useLocalToolsDir":true}}'

# 셸에 남은 키·서명·플래그 변수는 물려주지 않는다(build-app.sh 와 같은 까닭 — 지난 내부 빌드의 export 가 공개 빌드에 새지 않게)
unset AI_INBOX_PERMIT_KEYS_DEV AI_INBOX_PERMIT_KEYS_PROD AI_INBOX_DEV_SERVER \
      TAURI_SIGNING_PRIVATE_KEY TAURI_SIGNING_PRIVATE_KEY_PATH TAURI_SIGNING_PRIVATE_KEY_PASSWORD \
      RUSTFLAGS CARGO_ENCODED_RUSTFLAGS CARGO_TARGET_DIR CARGO_BUILD_TARGET CARGO_BUILD_RUSTFLAGS RUSTC_WRAPPER \
      CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS

if [ "$DRY_RUN" = 1 ]; then
  echo "PERMIT_PROD=${AI_INBOX_PERMIT_KEYS_PROD:--}"
  echo "PERMIT_DEV=${AI_INBOX_PERMIT_KEYS_DEV:--}"
  echo "FEATURES=-"
  echo "DEV_SCREEN=${AI_INBOX_DEV_SERVER:--}"
  echo "UPDATER_SIGN=no"
  echo "PATH_REMAP=yes"
  echo "TARGET=$TARGET_TRIPLE"
  echo "BUNDLES=nsis"
  echo "TAURI_CONFIG=$CONFIG_OVERRIDE"
  exit 0
fi

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
WORK="${AI_INBOX_WINX_DIR:-$HOME/.cache/ai-inbox-winx}"
# 작업 폴더는 ~/.cache 아래만 — 아래에서 src 를 비우므로 엉뚱한 곳을 가리키면 멈춘다
case "$WORK" in
  "$HOME"/.cache/?*) ;;
  *) echo "작업 폴더는 ~/.cache 아래여야 합니다: $WORK" >&2; exit 2 ;;
esac
case "/$WORK/" in */../*|*/./*) echo "작업 폴더에 . · .. 를 쓰지 않는다: $WORK" >&2; exit 2 ;; esac
SRC="$WORK/src"
TARGET="$WORK/target"
OUT="$WORK/out"
# 경로 바꿔 적기는 RUSTFLAGS(공백 구분)로 넘긴다 — cargo-xwin 이 RUSTFLAGS 를 대상 전용 CARGO_TARGET_<대상>_RUSTFLAGS 에 합치고
# 자기 링크 옵션을 더한다(CARGO_ENCODED_RUSTFLAGS 는 cargo-xwin 이 지우지 않아 그 링크 옵션을 덮어 버린다). 그래서 경로에 공백이 있으면 멈춘다
case "$HOME$WORK" in *[[:space:]]*) echo "홈·작업 폴더 경로에 공백이 있으면 경로 바꿔 적기를 넘길 수 없습니다" >&2; exit 2 ;; esac

export PATH="$HOME/.cargo/bin:$PATH"
if command -v brew >/dev/null 2>&1 && [ -d "$(brew --prefix llvm 2>/dev/null)/bin" ]; then
  export PATH="$(brew --prefix llvm)/bin:$PATH"
fi
missing=""
for tool in cargo cargo-xwin makensis clang-cl llvm-rc npm npx python3 git; do
  command -v "$tool" >/dev/null 2>&1 || missing="$missing $tool"
done
[ -z "$missing" ] || { echo "도구가 없습니다:$missing (머리말의 '필요' 참고)" >&2; exit 4; }
rustup target list --installed 2>/dev/null | grep -qx "$TARGET_TRIPLE" || { echo "rustup target add $TARGET_TRIPLE 먼저" >&2; exit 4; }

free_gb() { df -g "$HOME" | awk 'NR==2 {print $4}'; }
echo "시작 $(date +%T) · 디스크 여유 $(free_gb)GB"
[ "$(free_gb)" -ge 10 ] || { echo "디스크 여유가 10GB 미만이라 시작하지 않습니다" >&2; exit 3; }

COMMIT="$(git -C "$ROOT" rev-parse --verify "$REF^{commit}")"
if [ "$REF" = "HEAD" ] && [ -n "$(git -C "$ROOT" status --porcelain --untracked-files=no)" ]; then
  echo "주의: 커밋하지 않은 변경은 빌드에 들어가지 않습니다(커밋 $COMMIT 를 빌드)" >&2
fi

# 소스 새로 풀기 — node_modules 는 package-lock.json 이 같으면 다시 쓴다
mkdir -p "$SRC" "$TARGET" "$OUT" "$WORK/xwin-cache"
find "$SRC" -mindepth 1 -maxdepth 1 ! -name node_modules -exec rm -rf {} +
git -C "$ROOT" archive --format=tar "$COMMIT" | tar -x -C "$SRC"
LOCK_SUM="$(shasum -a 256 "$SRC/package-lock.json" | awk '{print $1}')"
if [ ! -d "$SRC/node_modules" ] || [ "$(cat "$WORK/node_modules.lock-sha256" 2>/dev/null || true)" != "$LOCK_SUM" ]; then
  (cd "$SRC" && npm ci)
  printf '%s\n' "$LOCK_SUM" > "$WORK/node_modules.lock-sha256"
fi
VERSION="$(python3 -c 'import json,sys;print(json.load(open(sys.argv[1],encoding="utf-8"))["version"])' "$SRC/src-tauri/tauri.conf.json")"
printf '%s' "$CONFIG_OVERRIDE" > "$WORK/tauri-winx.json"

NSIS_DIR="$TARGET/$TARGET_TRIPLE/release/bundle/nsis"
EXE="$TARGET/$TARGET_TRIPLE/release/ai-inbox.exe"
# 앞선 빌드가 남긴 설치 파일·실행 파일이 이번 것으로 잘못 집히지 않게
rm -f "$NSIS_DIR"/*-setup.exe "$NSIS_DIR"/*-setup.exe.sig "$EXE"

export CARGO_TARGET_DIR="$TARGET"
export XWIN_CACHE_DIR="$WORK/xwin-cache"
export XWIN_ARCH="x86_64"
# 이 컴퓨터의 경로가 바이너리에 남지 않게 — 홈(cargo 레지스트리·rustup·작업 폴더)은 /home, 소스는 /build(뒤의 것이 이긴다)
export RUSTFLAGS="--remap-path-prefix=$HOME=/home --remap-path-prefix=$SRC=/build"

echo "빌드: 커밋 $COMMIT · 판 $VERSION · $TARGET_TRIPLE · NSIS · 업데이터 서명 없음"
cd "$SRC"
set -m   # 빌드를 자기 프로세스 묶음으로 — 디스크가 모자라면 묶음째 멈춘다
npx tauri build --ci --runner cargo-xwin --target "$TARGET_TRIPLE" --bundles nsis --config "$WORK/tauri-winx.json" -- --locked &
BPID=$!
MIN=999
while kill -0 "$BPID" 2>/dev/null; do
  F="$(free_gb)"
  [ "$F" -lt "$MIN" ] && MIN="$F"
  if [ "$F" -lt 8 ]; then
    echo "디스크 여유 ${F}GB < 8GB — 빌드를 멈춥니다 $(date +%T)" >&2
    kill -TERM -- "-$BPID" 2>/dev/null || true
    sleep 3
    kill -KILL -- "-$BPID" 2>/dev/null || true
    wait "$BPID" 2>/dev/null || true
    exit 9
  fi
  sleep 15
done
set +e
wait "$BPID"
RC=$?
set -e
set +m
echo "tauri build 종료 코드 $RC · $(date +%T) · 최저 여유 ${MIN}GB · 지금 여유 $(free_gb)GB"
[ "$RC" = 0 ] || exit "$RC"

shopt -s nullglob
found=("$NSIS_DIR"/*"_${VERSION}_x64-setup.exe")
shopt -u nullglob
[ "${#found[@]}" = 1 ] || { echo "설치 파일이 하나가 아닙니다(${#found[@]}개): $NSIS_DIR" >&2; exit 1; }
SETUP="${found[0]}"
[ -f "$EXE" ] || { echo "실행 파일이 없습니다: $EXE" >&2; exit 1; }

# 운영 빌드 확인 — 개발 서버 흔적(화면 묶음·실행 파일) · 이 컴퓨터의 경로(홈·작업 폴더·레포). 걸리면 설치 파일을 지우고 멈춘다
if ! python3 "$SRC/scripts/assert-no-dev.py" "$SRC/dist" "$EXE"; then
  rm -f "$SETUP"
  echo "운영 빌드에 개발 기능이 들어갔습니다 — 설치 파일을 지웠습니다" >&2
  exit 1
fi
if ! python3 "$SRC/scripts/assert-no-paths.py" "$HOME" "$SRC" "$ROOT" -- "$EXE"; then
  rm -f "$SETUP"
  echo "실행 파일에 이 컴퓨터의 경로가 남았습니다 — 설치 파일을 지웠습니다" >&2
  exit 1
fi

rm -f "$OUT"/*-setup.exe "$OUT"/*-setup.exe.sig "$OUT"/ai-inbox.exe
cp -f "$SETUP" "$OUT/"
cp -f "$EXE" "$OUT/ai-inbox.exe"
OUT_SETUP="$OUT/$(basename "$SETUP")"
echo "설치 파일: $OUT_SETUP"
echo "실행 파일(검사용): $OUT/ai-inbox.exe"
shasum -a 256 "$OUT_SETUP"
echo "다음: scripts/sign-win.sh --out <릴리스 폴더> \"$OUT_SETUP\""
