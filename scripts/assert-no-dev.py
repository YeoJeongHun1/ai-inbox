#!/usr/bin/env python3
"""운영(공개 릴리스) 산출물에 개발 서버 흔적과 직접 연결(p2p) 흔적이 없는지 확인한다 — 운영 빌드는 어떤 길로도 개발 서버를 고르지 못해야 하고,
직접 연결 기능(cargo 기능 `p2p` — webrtc·UDP)은 공개 빌드에 켜지 않는다(내부 시험 빌드는 `build-app.sh --dev-server --p2p` 일 때만).

찾는 것(값은 소스에서 읽는다 — 소스가 바뀌면 함께 따라간다. 못 읽으면 검사 자체를 실패로 본다):
  - 개발 서버 주소       src-tauri/src/relay/mod.rs 의 `pub const DEV_HOST: &str = "…";`
  - 개발 허가증 공개키   src-tauri/src/relay/permit.rs 의 `DEV_SERVER_KEYS` 값
  - 개발 키 파일 이름    src-tauri/src/relay/permit.rs 의 `DEV_KEY_FILE`
  - 개발 서버 화면 문구  "개발 서버"
  - 코노티 창 자체 시험  src-tauri/src/embed/selftest.rs 의 `pub const SELFTEST_ENV: &str = "…";`(이 이름으로 시작하는 환경 변수 전부 —
                         자체 시험 모드는 개발 서버 기능 빌드에만 있다)
  - 웹 스모크 관찰 스크립트  같은 파일의 `pub const SMOKE_KEY: &str = "…";`(관찰 스크립트가 쓰는 sessionStorage 열쇠 — 스크립트가
                         공개 산출물에 들어가지 않았는지)
  - 직접 연결 STUN 주소  src-tauri/src/relay/p2p/engine.rs 의 `STUN_PROD` 값(기능 p2p 에만 컴파일된다)
  - 직접 연결 webrtc 크레이트  src-tauri/Cargo.lock 의 `webrtc` 판으로 만든 `webrtc-<판>`(그 크레이트 소스 경로가 패닉 위치 글로 실행 파일에 남는다)
UTF-8 그대로와 JS 이스케이프(\\uXXXX)·UTF-16LE 꼴을 함께 본다.

사용: python3 scripts/assert-no-dev.py [--expect-dev] <파일·폴더·glob>...
  - 기본: 하나라도 나오면 종료 1(어느 파일에 어떤 항목이 — 값은 찍지 않고 이름표만)
  - --expect-dev: 거꾸로 개발 서버 주소가 적어도 한 파일에 있어야 통과(내부 시험 빌드가 기능을 실제로 켰는지 · 이 검사가 헛돌지 않는지)
  - --expect-p2p: 거꾸로 직접 연결 흔적(STUN 주소·webrtc 크레이트)이 적어도 한 파일에 있어야 통과(내부 시험 빌드 `--p2p` 확인용 —
    공개 빌드 판정은 그대로: 플래그 없이 돌리면 직접 연결 흔적 하나로도 실패)
  - 인자가 가리키는 파일이 하나도 없으면 종료 2(빈 검사로 통과하지 않게)
scripts/build-app.sh·build-win-xwin.sh·sign-win.sh 가 빌드 뒤·서명 전에 화면 묶음(dist)과 실행 파일(.app·.exe)에 돌린다.
화면 묶음은 실행 파일 안에 압축돼 들어가므로 dist 를 따로 본다. 외부 패키지 없음.
"""
import glob, os, re, sys

# Windows 러너의 콘솔 인코딩(cp1252 등)으로 한국어 안내를 찍다가 UnicodeEncodeError 로 죽지 않게 — 출력은 늘 UTF-8
# (워크플로도 PYTHONUTF8=1 을 준다. 둘 중 하나만 있어도 된다)
for _stream in (sys.stdout, sys.stderr):
    try:
        _stream.reconfigure(encoding="utf-8", errors="replace")
    except (AttributeError, ValueError):
        pass

sys.dont_write_bytecode = True
ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
UI_TEXT = "개발 서버"


def read(rel):
    with open(os.path.join(ROOT, rel), encoding="utf-8") as f:
        return f.read()


def needles(root=None):
    """(이름표, 문자열) 목록 — 소스에서 읽는다"""
    global ROOT
    if root:
        ROOT = root
    relay = read("src-tauri/src/relay/mod.rs")
    permit = read("src-tauri/src/relay/permit.rs")
    selftest = read("src-tauri/src/embed/selftest.rs")
    engine = read("src-tauri/src/relay/p2p/engine.rs")
    lock = read("src-tauri/Cargo.lock")
    stun = re.search(r"pub const STUN_PROD: &\[&str\] = &\[([^\]]*)\];", engine)
    webrtc = re.search(r'name = "webrtc"\nversion = "([^"]+)"', lock)
    host = re.search(r'pub const DEV_HOST: &str = "([^"]+)";', relay)
    keys = re.search(r"pub const DEV_SERVER_KEYS: \[&str; \d+\] = \[([^\]]*)\];", permit)
    key_file = re.search(r'pub const DEV_KEY_FILE: &str = "([^"]+)";', permit)
    st_env = re.search(r'pub const SELFTEST_ENV: &str = "([^"]+)";', selftest)
    smoke = re.search(r'pub const SMOKE_KEY: &str = "([^"]+)";', selftest)
    if not (host and keys and key_file and st_env and smoke and stun and webrtc and re.findall(r'"([^"]+)"', stun.group(1))):
        raise SystemExit("소스에서 표식(DEV_HOST · DEV_SERVER_KEYS · DEV_KEY_FILE · SELFTEST_ENV · SMOKE_KEY · STUN_PROD · Cargo.lock webrtc)을 찾지 못했습니다 — 이 스크립트를 소스에 맞추세요")
    out = [("개발 서버 주소(DEV_HOST)", host.group(1))]
    out += [("개발 허가증 공개키(DEV_SERVER_KEYS)", k) for k in re.findall(r'"([^"]+)"', keys.group(1))]
    out += [("개발 키 파일 이름(DEV_KEY_FILE)", key_file.group(1)), ("개발 서버 화면 문구", UI_TEXT)]
    out += [("코노티 창 자체 시험 표식(SELFTEST_ENV)", st_env.group(1)), ("코노티 창 웹 스모크 표식(SMOKE_KEY)", smoke.group(1))]
    out += [("직접 연결 STUN 주소(STUN_PROD)", s) for s in re.findall(r'"([^"]+)"', stun.group(1))]
    out += [("직접 연결 webrtc 크레이트", "webrtc-" + webrtc.group(1))]
    return out


def forms(text):
    """찾을 바이트 꼴 — UTF-8 · JS 이스케이프(소·대문자) · UTF-16LE"""
    out = {text.encode("utf-8"), text.encode("utf-16-le")}
    if any(ord(c) > 0x7F for c in text):
        for fmt in ("\\u{:04x}", "\\u{:04X}"):
            out.add("".join(fmt.format(ord(c)) if ord(c) > 0x7F else c for c in text).encode("ascii"))
    return out


def files_of(args):
    found, missing = [], []
    for a in args:
        paths = glob.glob(a, recursive=True) if any(ch in a for ch in "*?[") else ([a] if os.path.exists(a) else [])
        if not paths:
            missing.append(a)
        for p in paths:
            if os.path.isdir(p):
                for d, _, names in os.walk(p):
                    for n in names:
                        q = os.path.join(d, n)
                        if os.path.isfile(q) and not os.path.islink(q):
                            found.append(q)
            elif os.path.isfile(p):
                found.append(p)
    return sorted(set(found)), missing


def scan(files, items):
    """[(파일, 이름표)] — 이름표마다 파일당 한 번"""
    hits = []
    pats = [(label, forms(value)) for label, value in items]
    for f in files:
        with open(f, "rb") as h:
            data = h.read()
        for label, fs in pats:
            if any(x in data for x in fs):
                hits.append((f, label))
    return hits


def main(argv):
    expect_dev = "--expect-dev" in argv
    expect_p2p = "--expect-p2p" in argv
    args = [a for a in argv if a not in ("--expect-dev", "--expect-p2p")]
    if not args or any(a.startswith("--") for a in args):
        print("사용: python3 scripts/assert-no-dev.py [--expect-dev] [--expect-p2p] <파일·폴더·glob>...", file=sys.stderr)
        return 2
    files, missing = files_of(args)
    if missing:
        print("없는 경로(검사하지 못함): " + ", ".join(missing), file=sys.stderr)
        return 2
    if not files:
        print("검사할 파일이 없습니다", file=sys.stderr)
        return 2
    items = needles()
    hits = scan(files, items)
    if expect_p2p:
        p2p_hits = [f for f, label in hits if label.startswith("직접 연결")]
        if not p2p_hits:
            print(f"직접 연결(p2p) 내부 시험 빌드인데 직접 연결 흔적이 어느 파일에도 없습니다(파일 {len(files)}개) — 기능 p2p 가 빠졌다", file=sys.stderr)
            return 1
        print(f"내부 시험 빌드 확인: 직접 연결 기능이 들어 있음(파일 {len(set(p2p_hits))}개 / {len(files)}개)")
        if not expect_dev:
            return 0
    if expect_dev:
        host_hits = [f for f, label in hits if label.startswith("개발 서버 주소")]
        if not host_hits:
            print(f"내부 시험 빌드인데 개발 서버 주소가 어느 파일에도 없습니다(파일 {len(files)}개) — 기능 dev-server·AI_INBOX_DEV_SERVER=1 이 빠졌다", file=sys.stderr)
            return 1
        print(f"내부 시험 빌드 확인: 개발 서버 기능이 들어 있음(파일 {len(host_hits)}개 / {len(files)}개)")
        return 0
    if hits:
        for f, label in hits:
            try:
                rel = os.path.relpath(f)
            except ValueError:  # Windows 다른 드라이브
                rel = f
            print(f"개발 흔적: {label} — {f if rel.startswith('..') else rel}", file=sys.stderr)
        print(f"운영 산출물에 개발 서버·직접 연결 흔적 {len(hits)}건 — 공개 릴리스로 내보내지 마라(기능 dev-server·p2p · AI_INBOX_DEV_SERVER 를 끄고 다시 빌드)", file=sys.stderr)
        return 1
    print(f"개발 흔적 없음: 파일 {len(files)}개 · 항목 {len(items)}개")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
