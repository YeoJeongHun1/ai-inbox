#!/usr/bin/env python3
"""옛 저장소(ai-inbox) 브리지 릴리스에 올릴 latest.json 을 점검한다 — 절차는 docs/RELEASE-BRIDGE.md.
아무것도 올리지 않는다. 통과하면 사람이 실행할 명령을 출력만 한다. 외부 패키지 없음.

사용: bridge-check.py <latest.json 경로 또는 https 주소> [--download] [--repo 소유자/이름] [--older-than 판]
  - 판이 옛 판(--older-than, 기본 0.10.1)보다 새것인지 — 같거나 낮으면 옛 설치본이 알림을 받지 못한다
  - 모든 플랫폼 주소가 새 저장소의 그 판 자산(https://github.com/<repo>/releases/download/v<판>/…)인지
  - 서명마다 키 ID 가 tauri.conf.json 의 업데이터 공개키와 같고, 신뢰 주석이 전역 서명으로 덮여 있으며(받지 않고도 확인된다),
    그 주석에 판(version:)이 **있고** 목록의 판과 같은지 — 판이 없는 서명은 거절한다(새 판은 requireSignedVersion 으로 받지 않고,
    옛 판 서명을 새 판 번호와 짝지은 목록을 가려낼 수 없다)
  - --download: 자산을 받아 파일 서명까지 검증(옛 설치본이 하는 것과 같은 검사)
  - 저장하는 latest.json 은 **점검한 그 바이트**다(다시 받지 않는다 — 점검과 저장 사이에 목록이 바뀌어도 점검 안 된 것을 올리지 않게)
"""
import base64, hashlib, importlib.util, json, os, re, sys, tempfile, urllib.request

sys.dont_write_bytecode = True  # 레포 안에 __pycache__ 를 남기지 않는다

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
CONF = os.path.join(ROOT, "src-tauri", "tauri.conf.json")
spec = importlib.util.spec_from_file_location("verify_sig", os.path.join(ROOT, "scripts", "verify-sig.py"))
vs = importlib.util.module_from_spec(spec)
spec.loader.exec_module(vs)


def semver(v):
    m = re.fullmatch(r"v?(\d+)\.(\d+)\.(\d+)", v.strip())
    if not m:
        sys.exit(f"판 형식이 아닙니다: {v}")
    return tuple(int(x) for x in m.groups())


def fetch(src):
    if src.startswith("https://"):
        with urllib.request.urlopen(src, timeout=60) as r:
            return r.read()
    with open(src, "rb") as f:
        return f.read()


def main():
    args = sys.argv[1:]
    if not args or args[0].startswith("-"):
        sys.exit(__doc__)
    src, download = args[0], "--download" in args
    repo = args[args.index("--repo") + 1] if "--repo" in args else "YeoJeongHun1/conoti-ai"
    older = args[args.index("--older-than") + 1] if "--older-than" in args else "0.10.1"

    raw = fetch(src)  # 한 번만 받는다 — 아래에서 점검하는 것도, 마지막에 저장하는 것도 이 바이트
    doc = json.loads(raw)
    version = doc["version"]
    if semver(version) <= semver(older):
        sys.exit(f"판 {version} 이 옛 판 {older} 보다 새것이 아닙니다 — 옛 설치본에 알림이 가지 않습니다")
    base = f"https://github.com/{repo}/releases/download/v{version.lstrip('v')}/"

    pub_text = base64.b64decode(json.load(open(CONF))["plugins"]["updater"]["pubkey"])
    pk = base64.b64decode(vs.minisign_lines(pub_text)[1])
    pk_id, pk_key = pk[2:10], pk[10:42]
    platforms = doc.get("platforms") or {}
    for need in ("darwin-aarch64", "darwin-x86_64", "windows-x86_64"):
        if need not in platforms:
            sys.exit(f"플랫폼 {need} 이 없습니다 — 그 옛 설치본은 업데이트를 못 받습니다")
    for name, p in sorted(platforms.items()):
        url = p["url"]
        if not url.startswith(base):
            sys.exit(f"{name}: 주소가 새 저장소의 {version} 자산이 아닙니다: {url}")
        lines = vs.minisign_lines(base64.b64decode(p["signature"]))
        sg = base64.b64decode(lines[1])
        if sg[2:10] != pk_id:
            sys.exit(f"{name}: 서명 키 ID 가 tauri.conf.json 공개키와 다릅니다 — 옛 설치본이 거절합니다")
        trusted = lines[2].split("trusted comment: ", 1)[1]
        # 신뢰 주석은 전역 서명(파일 서명 + 주석)이 덮는다 — 파일을 받지 않아도 확인할 수 있으니, 판을 믿기 전에 늘 본다
        if not vs.verify(pk_key, sg[10:74] + trusted.encode(), base64.b64decode(lines[3])):
            sys.exit(f"{name}: 신뢰 주석의 전역 서명이 맞지 않습니다 — 주석(판)이 바뀌었습니다")
        signed = vs.signed_version(trusted)
        if signed is None:
            sys.exit(f"{name}: 서명의 신뢰 주석에 판(version:)이 없습니다 — 새 판(requireSignedVersion)이 받지 않고, 판 바꿔치기를 가려낼 수 없습니다")
        if semver(signed) != semver(version):
            sys.exit(f"{name}: 서명된 판 {signed} 과 목록의 판 {version} 이 다릅니다 — 업데이터가 거절합니다")
        if download:
            data = fetch(url)
            msg = hashlib.blake2b(data).digest() if sg[:2] == b"ED" else data
            if not vs.verify(pk_key, msg, sg[10:74]):
                sys.exit(f"{name}: 받은 파일의 서명이 맞지 않습니다")
            print(f"  {name}: 받음 {len(data)} 바이트 · 서명 통과")
        else:
            print(f"  {name}: 주소·키 ID·판 통과")
    print(f"통과: {version} · 키 ID {pk_id[::-1].hex().upper()} · {len(platforms)} 플랫폼 · 모두 {base}")
    # 자산 이름이 정확히 latest.json 이어야 옛 주소(releases/latest/download/latest.json)가 찾는다
    out_dir = tempfile.mkdtemp(prefix="bridge-")
    out = os.path.join(out_dir, "latest.json")
    with open(out, "wb") as f:
        f.write(raw)  # 점검한 바이트 그대로(다시 받지 않는다 — TOCTOU)
    print("\n다음은 사람이 직접(승인 뒤) — 옛 저장소에 이 목록 하나만 둔 릴리스를 Latest 로(태그는 v 로 시작하지 않게 — 옛 워크플로가 돌지 않는다):")
    print(f"  gh release create moved-to-conoti-ai '{out}' --repo YeoJeongHun1/ai-inbox --target main --latest \\")
    print(f"    --title 'Conoti AI {version} 으로 이사' --notes 'AI Inbox 는 Conoti AI 로 이름이 바뀌었습니다. 앱 안 업데이트가 새 저장소(github.com/{repo})의 {version} 을 설치합니다. 새 소식·설치 파일은 그 저장소에서.'")

if __name__ == "__main__":
    main()
