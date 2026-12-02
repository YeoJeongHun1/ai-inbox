#!/bin/bash
# Conoti AI Windows 설치 파일(NSIS `*-setup.exe`)에 업데이터 서명(.sig)을 단다 — 맥에서(업데이터 서명 개인키는 맥에만 있다).
#
# 입력은 업데이터 서명 없이 빌드한 설치 파일 하나 — scripts/build-win-xwin.sh 가 맥에서 교차 빌드한 것, 또는 Windows PC 에서
# `createUpdaterArtifacts:false` 로 빌드해 가져온 것. 순서(어느 단계든 실패하면 서명 파일을 남기지 않고 멈춘다):
#   1. 판 = tauri.conf.json 의 version. 설치 파일 이름의 판(`_<판>_`)이 다르면 멈춘다
#   2. 설치 파일 안의 실행 파일(ai-inbox.exe — 7-Zip 으로 꺼낸다. 없으면 --app-exe)에 개발 서버 흔적(assert-no-dev.py)과
#      이 컴퓨터의 경로(assert-no-paths.py)가 없는지 — **서명하기 전에** 본다(흔적이 있는 빌드에는 서명을 만들지 않는다)
#   3. 이름의 공백을 `-` 로 바꾼 사본(GitHub 첨부 이름 = latest.json 주소)을 만들고 `tauri signer sign --app-version <판>` → `<사본>.sig`
#   4. verify-sig.py 로 업데이터 공개키(tauri.conf.json)·서명된 판을 검증하고 SHA-256 을 찍는다
# 서명 키·암호는 build-app.sh 와 같은 곳(~/.ai-inbox/secrets/updater.key · updater.password, 레포 밖 · 600)에서만 읽는다.
# 키는 경로로(TAURI_SIGNING_PRIVATE_KEY_PATH), 암호는 이 셸 변수로만 읽어 서명 프로세스 환경에 넘긴다 — argv·로그·셸 기록에 값이 남지 않는다
# (`-p` 로 암호를 명령줄에 넘기지 않는다).
#
# 사용: scripts/sign-win.sh [--out <폴더>] [--app-exe <실행 파일>] [--forbid <경로>]... [--conf <tauri.conf.json>] <설치 파일.exe>
#   --out      사본·서명을 둘 폴더(기본: 설치 파일 옆). 이름에 공백이 없고 같은 폴더면 그 파일에 바로 서명한다
#   --app-exe  설치 파일에서 꺼내지 않고 이 실행 파일을 검사한다(7-Zip 이 없을 때 — 같은 빌드의 target/…/release/ai-inbox.exe)
#   --forbid   실행 파일에 없어야 할 경로를 더한다(Windows PC 에서 빌드했으면 그 PC 의 사용자 폴더·소스 위치)
#   --conf     판·공개키를 읽을 설정(기본 src-tauri/tauri.conf.json — 시험용 임시 키로 돌릴 때만 바꾼다)
# 서명 위치를 바꿔 시험할 때만 AI_INBOX_SECRETS_DIR(build-app.sh 와 같은 변수).
set -euo pipefail
set +x   # 어떤 이유로든 값이 추적 출력에 찍히지 않게
umask 077

die() { echo "서명하지 않음: $*" >&2; exit 1; }

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
CONF="$ROOT/src-tauri/tauri.conf.json"
OUT=""
APP_EXE=""
FORBID=()
INPUT=""
while [ $# -gt 0 ]; do
  case "$1" in
    --out) [ $# -ge 2 ] || die "--out 다음에 폴더"; OUT="$2"; shift 2 ;;
    --app-exe) [ $# -ge 2 ] || die "--app-exe 다음에 파일"; APP_EXE="$2"; shift 2 ;;
    --forbid) [ $# -ge 2 ] || die "--forbid 다음에 경로"; FORBID+=("$2"); shift 2 ;;
    --conf) [ $# -ge 2 ] || die "--conf 다음에 파일"; CONF="$2"; shift 2 ;;
    -*) echo "모르는 옵션: $1" >&2; exit 2 ;;
    *) [ -z "$INPUT" ] || { echo "설치 파일은 하나만" >&2; exit 2; }; INPUT="$1"; shift ;;
  esac
done
[ -n "$INPUT" ] || { echo "사용: scripts/sign-win.sh [--out 폴더] [--app-exe 실행 파일] [--forbid 경로]... [--conf tauri.conf.json] <설치 파일.exe>" >&2; exit 2; }
[ -f "$INPUT" ] || die "설치 파일이 없습니다: $INPUT"
[ -f "$CONF" ] || die "설정 파일이 없습니다: $CONF"

BASE="$(basename "$INPUT")"
case "$BASE" in *-setup.exe) ;; *) die "NSIS 설치 파일(*-setup.exe)이 아닙니다: $BASE" ;; esac
[ "$(head -c 2 "$INPUT")" = "MZ" ] || die "Windows 실행 파일(MZ)이 아닙니다: $BASE"

VERSION="$(python3 -c 'import json,sys;print(json.load(open(sys.argv[1],encoding="utf-8"))["version"])' "$CONF")"
printf '%s' "$VERSION" | grep -Eq '^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?$' || die "설정의 판 꼴이 아닙니다: $VERSION"
case "$BASE" in *"_${VERSION}_"*) ;; *) die "설치 파일 이름의 판이 설정 판 $VERSION 과 다릅니다: $BASE" ;; esac

TAURI="$ROOT/node_modules/.bin/tauri"
[ -x "$TAURI" ] || die "tauri CLI 가 없습니다($TAURI) — 레포에서 npm ci 먼저"

SECRETS="${AI_INBOX_SECRETS_DIR:-$HOME/.ai-inbox/secrets}"
KEY_FILE="$SECRETS/updater.key"
PW_FILE="$SECRETS/updater.password"
for f in "$KEY_FILE" "$PW_FILE"; do
  [ -f "$f" ] || die "업데이터 서명 파일이 없습니다: $f — 서명 개인키는 이 맥의 비밀 폴더에만 둔다(build-app.sh 와 같은 곳)"
  # 다른 사용자가 읽을 수 있으면 멈춘다(값은 찍지 않는다)
  perm=$(stat -f '%Lp' "$f" 2>/dev/null || stat -c '%a' "$f")
  case "$perm" in *00) ;; *) die "권한이 넓습니다($perm): $f — chmod 600 하세요" ;; esac
done

# 첨부 이름(공백 → -) 사본·서명의 자리 — 지난 실행이 남긴 사본·서명부터 지운다(이번에 멈추면 아무것도 남지 않게 ·
# 옛 .sig 가 남아 검증을 속이지 않게). 설치 파일 자체에 바로 서명할 때(이름에 공백이 없고 같은 폴더)는 그 파일을 지우지 않는다
OUT="${OUT:-$(dirname "$INPUT")}"
mkdir -p "$OUT"
OUT="$(cd "$OUT" && pwd)"
INPUT_ABS="$(cd "$(dirname "$INPUT")" && pwd)/$BASE"
NAME="${BASE// /-}"
ASSET="$OUT/$NAME"
drop_asset() { rm -f "$ASSET.sig"; [ "$INPUT_ABS" = "$ASSET" ] || rm -f "$ASSET"; }
drop_asset

WORK="$(mktemp -d "${TMPDIR:-/tmp}/sign-win.XXXXXX")"
cleanup() { rm -rf "$WORK"; }
trap cleanup EXIT

# 2. 실행 파일 검사 — 서명하기 전에
if [ -z "$APP_EXE" ]; then
  SEVEN="$(command -v 7zz || command -v 7z || true)"
  [ -n "$SEVEN" ] || die "설치 파일 안의 실행 파일을 꺼낼 7-Zip(7zz)이 없습니다 — brew install sevenzip, 또는 --app-exe 로 같은 빌드의 ai-inbox.exe"
  "$SEVEN" x -y -bd -o"$WORK/x" "$INPUT" >/dev/null || die "설치 파일을 풀지 못했습니다: $BASE"
  found=()
  while IFS= read -r -d '' f; do found+=("$f"); done < <(find "$WORK/x" -type f -name ai-inbox.exe -print0)
  [ "${#found[@]}" = 1 ] || die "설치 파일 안에 ai-inbox.exe 가 하나가 아닙니다(${#found[@]}개)"
  APP_EXE="${found[0]}"
  CHECK_DEV=("$WORK/x")
else
  [ -f "$APP_EXE" ] || die "실행 파일이 없습니다: $APP_EXE"
  [ "$(head -c 2 "$APP_EXE")" = "MZ" ] || die "Windows 실행 파일(MZ)이 아닙니다: $APP_EXE"
  CHECK_DEV=("$APP_EXE")
fi
python3 "$ROOT/scripts/assert-no-dev.py" "${CHECK_DEV[@]}" || die "운영 빌드가 아닙니다(개발 서버 흔적) — 이 설치 파일은 올리지 않는다"
python3 "$ROOT/scripts/assert-no-paths.py" "$HOME" "$ROOT" ${FORBID[@]+"${FORBID[@]}"} -- "$APP_EXE" || die "실행 파일에 빌드한 컴퓨터의 경로가 남았습니다"

# 3. 첨부 이름 사본에 서명
[ "$INPUT_ABS" = "$ASSET" ] || cp -f "$INPUT" "$ASSET"
chmod 644 "$ASSET"

unset TAURI_SIGNING_PRIVATE_KEY TAURI_SIGNING_PRIVATE_KEY_PATH TAURI_SIGNING_PRIVATE_KEY_PASSWORD
# 값은 이 셸 안에서만 — echo·printf·set -x 로 내보내지 않는다. 서명 프로세스의 출력(서명 파일 위치·공개 서명)은 버리고 오류만 보인다
PW="$(cat "$PW_FILE")"
if ! TAURI_SIGNING_PRIVATE_KEY_PATH="$KEY_FILE" TAURI_SIGNING_PRIVATE_KEY_PASSWORD="$PW" \
     "$TAURI" signer sign --app-version "$VERSION" "$ASSET" >/dev/null; then
  PW=""
  drop_asset
  die "tauri signer sign 실패"
fi
PW=""
[ -s "$ASSET.sig" ] || { drop_asset; die "서명(.sig)이 만들어지지 않았습니다"; }
chmod 644 "$ASSET.sig"

# 4. 공개키로 검증(서명된 판 = 설정 판까지) — 실패하면 사본·서명을 지운다
if ! python3 "$ROOT/scripts/verify-sig.py" "$ASSET" "$ASSET.sig" "$CONF"; then
  drop_asset
  die "서명 검증 실패"
fi
echo "서명: $ASSET.sig (판 $VERSION)"
echo "SHA-256:"
shasum -a 256 "$ASSET" "$ASSET.sig" | sed "s#  $OUT/#  #"
