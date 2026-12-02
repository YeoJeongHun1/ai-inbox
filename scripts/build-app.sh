#!/bin/bash
# Conoti AI 릴리스 빌드 — 업데이터 서명(.sig)까지 만든다.
#
# 서명 키·암호는 ~/.ai-inbox/secrets/updater.key · updater.password 에서만 읽어(레포에 없다)
# 이 스크립트의 셸 변수로 export 한다 — 컴파일(`tauri build --no-bundle`)이 끝난 뒤 **묶기·서명(`tauri bundle`) 프로세스에만** 상속되고
# argv·로그·셸 기록에 값이 남지 않는다.
# 빌드 산출물은 src-tauri/.cargo/config.toml 의 target-dir(예: ~/.cache/ai-inbox/target) 로 간다.
#
# 사용: scripts/build-app.sh                 # 공개 빌드: .app + .app.tar.gz + .sig 를 만들고 서명을 검증한다 — 운영 서버에만 붙는 빌드(이 맥의 CPU 판만)
#       scripts/build-app.sh --universal     # 공개 릴리스: 위와 같되 universal(arm64 + x86_64) .app·.app.tar.gz·.sig + .dmg —
#                                            # latest.json 이 한 묶음을 darwin-aarch64·darwin-x86_64 에 함께 싣는다(scripts/make-latest.py 가 확인).
#                                            # rustup 대상 aarch64-apple-darwin·x86_64-apple-darwin 이 있어야 한다
#       scripts/build-app.sh --dev-server    # 내부 시험: 개발 서버를 고를 수 있는 빌드(cargo 기능 dev-server + 화면 상수 AI_INBOX_DEV_SERVER=1
#                                            # + 개발 서버 허가증 공개키). **업데이터 서명을 하지 않는다**(.app 만). --dev-permit 은 옛 이름(같은 뜻)
#       scripts/build-app.sh --dev-server --p2p   # 내부 시험 + 직접 연결(cargo 기능 p2p — webrtc·UDP). --p2p 는 --dev-server 와 함께일 때만 받는다
#                                            # (공개 빌드·--universal 에는 넣을 길이 없다 — 공개 빌드 절은 기능 없이 컴파일하고 assert-no-dev.py 가 직접 연결 흔적도 막는다)
#       scripts/build-app.sh [--dev-server [--p2p]] --dry-run   # 정한 값(기능·키 이름·서명 여부)만 찍고 끝낸다 — 서명 키를 읽지 않는다(시험 src-tauri/tests/release_scripts.rs)
# 빌드 뒤 scripts/assert-no-dev.py 로 산출물(dist·.app)을 본다 — 공개 릴리스는 개발 서버 흔적이 하나라도 있으면 멈추고,
# 내부 시험 빌드는 개발 서버 기능이 실제로 들어갔는지(--p2p 면 직접 연결 기능까지) 확인한다.
# 공개 릴리스는 컴파일 때 이 컴퓨터의 경로(홈 폴더 = 사용자 이름 · 레포 위치)를 바꿔 적고(--remap-path-prefix),
# 빌드 뒤 scripts/assert-no-paths.py 로 실행 파일에 홈·레포 경로가 한 군데도 없는지 본다(있으면 업데이트 묶음을 지우고 멈춘다).
set -euo pipefail

# 개발 서버의 허가증 서명 공개키(kid:b64url) — 공개값(비밀키는 개발 서버에만). 운영 키 자리는 비워 둔다(permit.rs PROD_PINNED).
# 기본 빌드에는 들어가지 않고 --dev-permit 일 때만 빌드 환경 변수 AI_INBOX_PERMIT_KEYS_DEV 로 넘긴다. 값은 permit.rs 시험이 검사한다
# (permit.rs DEV_SERVER_KEYS 와 같아야 한다 — 운영 자리에 들어가면 컴파일이 멈춘다)
DEV_PERMIT_KEYS="dev-1:zvOmUaSmqxwkA0_7P5Iv9A6-_Pd7MfbpgC7z11yaRjc"

DEV_BUILD=0
DRY_RUN=0
UNIVERSAL=0
P2P=0
for arg in "$@"; do
  case "$arg" in
    --dev-server|--dev-permit) DEV_BUILD=1 ;;
    --p2p) P2P=1 ;;
    --universal) UNIVERSAL=1 ;;
    --dry-run) DRY_RUN=1 ;;
    *) echo "모르는 옵션: $arg — 공개 빌드는 옵션 없이(릴리스는 --universal), 내부 시험 빌드는 --dev-server [--p2p]" >&2; exit 2 ;;
  esac
done
if [ "$DEV_BUILD" = 1 ] && [ "$UNIVERSAL" = 1 ]; then
  echo "--universal 은 공개 릴리스 빌드에만 — 내부 시험 빌드(--dev-server)와 함께 쓰지 않는다" >&2
  exit 2
fi
# 직접 연결(p2p)은 내부 시험 빌드에만 — 공개 빌드(옵션 없음·--universal)에 붙이면 멈춘다
if [ "$P2P" = 1 ] && [ "$DEV_BUILD" != 1 ]; then
  echo "--p2p 는 내부 시험 빌드(--dev-server)와 함께일 때만 — 공개 빌드에는 직접 연결 기능을 넣지 않는다" >&2
  exit 2
fi
# 공개 릴리스(--universal)의 대상·묶음 — 0.12.x 릴리스 워크플로의 macOS 빌드와 같다(universal .app · .dmg · 업데이트 묶음)
if [ "$UNIVERSAL" = 1 ]; then
  MAC_TARGET="universal-apple-darwin"
  MAC_BUNDLES="app,dmg"
else
  MAC_TARGET=""
  MAC_BUNDLES="app"
fi

# 셸에 남은 허가증 키·개발 화면 변수는 어떤 빌드에도 물려주지 않는다(지난 내부 빌드의 export 가 공개 빌드에 새던 길).
# 운영 키는 바이너리 상수(permit.rs PROD_PINNED)로만 넣는다. 개발 키·개발 화면은 --dev-server 일 때만 아래에서 다시 넣는다
unset AI_INBOX_PERMIT_KEYS_DEV AI_INBOX_PERMIT_KEYS_PROD AI_INBOX_DEV_SERVER
CONFIG_OVERRIDE=""
FEATURES=""
if [ "$DEV_BUILD" = 1 ]; then
  export AI_INBOX_PERMIT_KEYS_DEV="$DEV_PERMIT_KEYS"
  # 개발 서버 선택 — Rust(cargo 기능)와 화면(Vite 상수)을 함께 켠다. 어느 한쪽만 켜지면 build.rs·assert-no-dev.py 가 잡는다
  export AI_INBOX_DEV_SERVER=1
  FEATURES="dev-server"
  # 직접 연결(webrtc·UDP) — 화면은 실행 중 상태(`p2p_build`)로 스위치를 그리므로 화면 상수가 따로 없다
  if [ "$P2P" = 1 ]; then FEATURES="dev-server,p2p"; fi
  # 업데이터 서명 키를 읽지도 넘기지도 않고 업데이트 묶음(.app.tar.gz·.sig)을 만들지 않는다 — 업데이터는 고정 공개키로 검증되는 서명만
  # 받으므로, 이 빌드는 어떤 업데이트 목록(latest.json)에도 실을 수 없고 운영 판과 같은 번호(예: 0.12.0)로 사용자 설치본을 덮지 못한다
  unset TAURI_SIGNING_PRIVATE_KEY TAURI_SIGNING_PRIVATE_KEY_PASSWORD
  CONFIG_OVERRIDE='{"bundle":{"createUpdaterArtifacts":false}}'
fi
set +x   # 어떤 이유로든 값이 추적 출력에 찍히지 않게

if [ "$DRY_RUN" = 1 ]; then
  # 키 값은 찍지 않고 kid 만
  kids() {
    if [ -n "${1:-}" ]; then printf '%s' "$1" | tr ',' '\n' | sed 's/:.*//; s/^[[:space:]]*//' | paste -sd, -; else echo "-"; fi
  }
  echo "PERMIT_PROD=$(kids "${AI_INBOX_PERMIT_KEYS_PROD:-}")"
  echo "PERMIT_DEV=$(kids "${AI_INBOX_PERMIT_KEYS_DEV:-}")"
  echo "FEATURES=${FEATURES:--}"
  echo "DEV_SCREEN=${AI_INBOX_DEV_SERVER:--}"
  if [ "$DEV_BUILD" = 1 ]; then echo "UPDATER_SIGN=no"; else echo "UPDATER_SIGN=yes"; fi
  if [ "$DEV_BUILD" = 1 ]; then echo "PATH_REMAP=no"; else echo "PATH_REMAP=yes"; fi
  echo "TAURI_CONFIG=${CONFIG_OVERRIDE:--}"
  echo "TARGET=${MAC_TARGET:--}"
  echo "BUNDLES=$MAC_BUNDLES"
  exit 0
fi

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
export PATH="$HOME/.cargo/bin:$PATH"
cd "$ROOT"

bundle_dir() {
  # 산출물 위치 = cargo 가 알려 주는 target 디렉터리 · 번들 이름 = tauri.conf.json 의 productName(.app 이름·업데이트 묶음 이름이 여기서 나온다)
  TARGET="$(cd src-tauri && cargo metadata --format-version 1 --no-deps | python3 -c 'import json,sys;print(json.load(sys.stdin)["target_directory"])')"
  [ -n "$TARGET" ] && [ "$TARGET" != "/" ] || { echo "target 디렉터리를 알 수 없습니다" >&2; exit 1; }
  BUNDLE="$TARGET/${MAC_TARGET:+$MAC_TARGET/}release/bundle/macos"
  DMG_DIR="$TARGET/${MAC_TARGET:+$MAC_TARGET/}release/bundle/dmg"
  PRODUCT="$(python3 -c 'import json,sys;print(json.load(open(sys.argv[1]))["productName"])' src-tauri/tauri.conf.json)"
}

if [ "$DEV_BUILD" = 1 ]; then
  echo "내부 시험 빌드: 개발 서버 선택(기능 $FEATURES)·개발 허가증 공개키를 넣고 업데이터 서명·업데이트 묶음 없이 빌드합니다(공개 릴리스에 쓰지 않는다)"
  [ -d node_modules ] || npm ci
  npx tauri build --bundles app --features "$FEATURES" --config "$CONFIG_OVERRIDE"
  bundle_dir
  # 앞선 공개 빌드가 남긴 업데이트 묶음·서명은 이 .app 의 것이 아니다 — 함께 올라가는 일이 없게 치운다
  rm -f "$BUNDLE/$PRODUCT.app.tar.gz" "$BUNDLE/$PRODUCT.app.tar.gz.sig"
  # 개발 서버 기능이 화면(dist)과 실행 파일(.app) 양쪽에 실제로 들어갔나 — 한쪽만 켜진 빌드는 여기서 멈춘다
  python3 scripts/assert-no-dev.py --expect-dev dist
  python3 scripts/assert-no-dev.py --expect-dev "$BUNDLE/$PRODUCT.app"
  # --p2p 면 직접 연결 기능이 실행 파일에 실제로 들어갔나(기능 이름 오타·전달 실패로 빠진 빌드는 여기서 멈춘다)
  if [ "$P2P" = 1 ]; then python3 scripts/assert-no-dev.py --expect-p2p "$BUNDLE/$PRODUCT.app"; fi
  echo "앱: $BUNDLE/$PRODUCT.app (업데이터 서명 없음 — 직접 열어 시험만, 업데이트로 배포하지 않는다)"
  exit 0
fi

SECRETS="${AI_INBOX_SECRETS_DIR:-$HOME/.ai-inbox/secrets}"
KEY_FILE="$SECRETS/updater.key"
PW_FILE="$SECRETS/updater.password"

for f in "$KEY_FILE" "$PW_FILE"; do
  [ -f "$f" ] || { echo "서명 파일이 없습니다: $f" >&2; exit 1; }
  # 다른 사용자가 읽을 수 있으면 멈춘다(값은 찍지 않는다)
  perm=$(stat -f '%Lp' "$f" 2>/dev/null || stat -c '%a' "$f")
  case "$perm" in *00) ;; *) echo "권한이 넓습니다($perm): $f — chmod 600 하세요" >&2; exit 1;; esac
done

if [ "$UNIVERSAL" = 1 ]; then
  for t in aarch64-apple-darwin x86_64-apple-darwin; do
    rustup target list --installed 2>/dev/null | grep -qx "$t" || { echo "universal 빌드에 rustup 대상 $t 가 없습니다 — rustup target add $t" >&2; exit 1; }
  done
fi

[ -d node_modules ] || npm ci
# 공개 릴리스 — cargo 기능 없이(dev-server 꺼짐) · 화면 상수 없이(위에서 unset)
# 바이너리에 이 컴퓨터의 경로가 남지 않게 — 패닉 위치·의존 소스 경로의 홈(cargo 레지스트리·rustup)은 /home, 레포는 /build 로 적는다.
# 여러 개가 맞으면 뒤의 것이 이기므로 더 좁은 레포를 뒤에. CARGO_ENCODED_RUSTFLAGS(구분자 0x1f)라 경로에 공백이 있어도 갈라지지 않고,
# 이것이 있으면 RUSTFLAGS 는 쓰이지 않으니 함께 비운다(셸에 남은 값이 섞이지 않게). 내부 시험 빌드(--dev-server)에는 넣지 않는다
unset RUSTFLAGS
CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$HOME=/home"$'\x1f'"--remap-path-prefix=$ROOT=/build"
export CARGO_ENCODED_RUSTFLAGS
# 컴파일(화면 묶음 = beforeBuildCommand · cargo · build.rs)은 **서명 키 없이** — 빌드 중 도는 npm·vite 플러그인·build.rs 가
# 업데이터 개인키를 환경에서 읽지 못하게 묶기와 나눈다(0.12.x 릴리스 워크플로와 같은 순서)
unset TAURI_SIGNING_PRIVATE_KEY TAURI_SIGNING_PRIVATE_KEY_PASSWORD
# 앞선 빌드가 남긴 묶음·서명·DMG 가 이번 것으로 잘못 집히지 않게(묶기 단계가 다시 만든다)
bundle_dir
rm -rf "$BUNDLE" "$DMG_DIR"
if [ "$UNIVERSAL" = 1 ]; then
  npx tauri build --no-bundle --target universal-apple-darwin -- --locked
else
  npx tauri build --no-bundle -- --locked
fi

# 묶기(.app·업데이트 묶음)와 업데이터 서명만 키와 함께 — `tauri bundle` 은 컴파일하지 않는다(beforeBundleCommand 없음)
# 값은 이 셸 안에서만 — echo·printf·set -x 로 내보내지 않는다
TAURI_SIGNING_PRIVATE_KEY="$(cat "$KEY_FILE")"
TAURI_SIGNING_PRIVATE_KEY_PASSWORD="$(cat "$PW_FILE")"
export TAURI_SIGNING_PRIVATE_KEY TAURI_SIGNING_PRIVATE_KEY_PASSWORD
if [ "$UNIVERSAL" = 1 ]; then
  # CI=true — DMG 를 Finder 꾸미기(AppleScript) 없이 만든다(0.12.x 릴리스 워크플로의 DMG 와 같은 꼴 · 창을 띄우지 않는다)
  CI=true npx tauri bundle --bundles app,dmg --target universal-apple-darwin
else
  npx tauri bundle --bundles app
fi
unset TAURI_SIGNING_PRIVATE_KEY TAURI_SIGNING_PRIVATE_KEY_PASSWORD

bundle_dir
TGZ="$BUNDLE/$PRODUCT.app.tar.gz"
# 운영 빌드에 개발 서버 주소·선택 화면·개발 허가증 키가 없는지 — 하나라도 있으면 업데이트 묶음·서명을 지우고 멈춘다(올라가는 일이 없게)
if ! python3 scripts/assert-no-dev.py dist "$BUNDLE/$PRODUCT.app"; then
  rm -f "$TGZ" "$TGZ.sig"
  echo "운영 빌드에 개발 기능이 들어갔습니다 — 업데이트 묶음을 지웠습니다" >&2
  exit 1
fi
# 실행 파일에 이 컴퓨터의 홈·레포 경로가 남았는지 — 하나라도 있으면 업데이트 묶음·서명을 지우고 멈춘다
if ! python3 scripts/assert-no-paths.py "$HOME" "$ROOT" -- "$BUNDLE/$PRODUCT.app"; then
  rm -f "$TGZ" "$TGZ.sig"
  echo "실행 파일에 이 컴퓨터의 경로가 남았습니다 — 업데이트 묶음을 지웠습니다" >&2
  exit 1
fi
[ -f "$TGZ" ] || { echo "업데이트 묶음이 없습니다: $TGZ" >&2; exit 1; }
[ -f "$TGZ.sig" ] || { echo "서명(.sig)이 만들어지지 않았습니다" >&2; exit 1; }
if [ "$UNIVERSAL" = 1 ]; then
  # 한 묶음을 Intel·Apple Silicon 에 함께 싣는다 — 실행 파일에 두 CPU 판이 다 있어야 한다
  ARCHS="$(lipo -archs "$BUNDLE/$PRODUCT.app/Contents/MacOS/$(python3 -c 'import json,sys;print(json.load(open(sys.argv[1]))["mainBinaryName"])' src-tauri/tauri.conf.json)")"
  for arch in x86_64 arm64; do
    case " $ARCHS " in *" $arch "*) ;; *)
      rm -f "$TGZ" "$TGZ.sig"
      echo "universal 이 아닙니다($ARCHS — $arch 없음) — 업데이트 묶음을 지웠습니다" >&2; exit 1 ;;
    esac
  done
  shopt -s nullglob
  DMGS=("$DMG_DIR"/*.dmg)
  shopt -u nullglob
  [ "${#DMGS[@]}" = 1 ] || { echo "DMG 가 하나가 아닙니다(${#DMGS[@]}개): $DMG_DIR" >&2; exit 1; }
fi

# 키 환경변수는 묶기 직후에 지웠다 — 검증엔 공개키만 쓴다
python3 scripts/verify-sig.py "$TGZ" "$TGZ.sig" src-tauri/tauri.conf.json
echo "앱: $BUNDLE/$PRODUCT.app"
echo "서명 확인 끝: $TGZ.sig"
if [ "$UNIVERSAL" = 1 ]; then
  echo "DMG: ${DMGS[0]}"
fi
