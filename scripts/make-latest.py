#!/usr/bin/env python3
"""앱 안 업데이트가 읽는 목록 latest.json 을 만든다 — 외부 패키지 없음.

공개 릴리스는 맥에서 만든다(scripts/build-app.sh --universal · build-win-xwin.sh · sign-win.sh — 순서는 release.yml 머리말).
이 스크립트는 그 산출물(맥 업데이트 묶음 `*.app.tar.gz` + `.sig`, Windows 설치 파일 `*-setup.exe` + `.sig`)과
CHANGELOG 의 그 판 절로 목록을 짓고, 올리기 전에 다음을 확인한다(하나라도 어긋나면 멈춘다 — 목록을 쓰지 않는다):
  - 태그 판 = tauri.conf.json 판 · 릴리스 저장소 = 앱의 업데이트 주소(plugins.updater.endpoints)의 저장소
  - 각 `.sig` 가 tauri.conf.json 의 업데이터 공개키로 그 파일을 검증하고(scripts/verify-sig.py 와 같은 검증),
    신뢰 주석의 서명된 판(`version:`)이 태그 판과 같다 — 앱은 requireSignedVersion 이라 다르면 받지 않는다
  - 맥 묶음 하나를 darwin-aarch64·darwin-x86_64 두 자리에 싣으므로 그 안의 실행 파일이 유니버설(arm64 + x86_64)이다
  - 첨부 이름에 공백이 없다(GitHub 는 공백을 점으로 바꿔 주소가 어긋난다 — sign-win.sh 가 `-` 로 바꾼 사본을 만든다)
  - CHANGELOG 절이 있고 머리에 "(준비 중)" 이 남아 있지 않다
목록 꼴은 0.12.x 릴리스 워크플로가 짓던 것과 같다(version · notes · pub_date · platforms{darwin-aarch64, darwin-x86_64, windows-x86_64}{url, signature}).

사용: python3 scripts/make-latest.py --tag v0.13.0 --repo <소유자/저장소> \
          --mac <폴더>/Conoti-AI.app.tar.gz --win <폴더>/Conoti-AI_0.13.0_x64-setup.exe \
          --changelog CHANGELOG.md --conf src-tauri/tauri.conf.json --out <폴더>/latest.json
      (.sig 는 기본으로 각 파일 옆의 `<파일>.sig` — 다르면 --mac-sig · --win-sig)
시험: scripts/test-release-scripts.py
"""
import argparse, base64, datetime, hashlib, importlib.util, json, os, re, struct, sys, tarfile

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))

TAG = re.compile(r"^v(\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?)$")
REPO = re.compile(r"^[A-Za-z0-9-]+/[A-Za-z0-9._-]+$")
ASSET = re.compile(r"^[A-Za-z0-9._-]+$")
PUB_DATE = re.compile(r"^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z$")
# Mach-O 유니버설(fat) 머리 — 32비트 표 · 64비트 표
FAT_MAGIC, FAT_MAGIC_64 = 0xCAFEBABE, 0xCAFEBABF
CPU_X86_64, CPU_ARM64 = 0x01000007, 0x0100000C


def die(msg):
    raise SystemExit(f"latest.json 을 만들지 않음: {msg}")


def load_verify():
    spec = importlib.util.spec_from_file_location("verify_sig", os.path.join(HERE, "verify-sig.py"))
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def changelog_section(text, version):
    """`## 0.13.0` 또는 `## 0.13.0 (날짜)` 절 → (머리, 본문) — 앱의 update::notes_for · release-notes.py 와 같은 규칙"""
    heads, notes, on = [], [], False
    for line in text.splitlines():
        if line.startswith("## "):
            head = line[3:].strip()
            on = head == version or head.startswith(version + " ")
            if on:
                heads.append(head)
            continue
        if on:
            notes.append(line.rstrip())
    return heads, "\n".join(notes).strip()


def check_repo(conf, repo):
    if not REPO.match(repo or ""):
        die(f"저장소 이름 꼴(소유자/저장소)이 아니다: {repo!r}")
    endpoints = conf.get("plugins", {}).get("updater", {}).get("endpoints") or []
    want = f"https://github.com/{repo}/releases/"
    if not endpoints or not all(e.startswith(want) for e in endpoints):
        die(f"업데이트 주소 {endpoints} 가 릴리스 저장소 {repo} 가 아니다")


def check_signature(vs, conf, path, sig_path, version):
    """tauri 업데이터와 같은 검증 — 키 ID · 파일 서명 · 신뢰 주석까지 덮는 전역 서명 · 서명된 판. 돌려주는 값 = latest.json 에 싣는 서명 글"""
    name = os.path.basename(path)
    if not os.path.isfile(sig_path):
        die(f"{name}: 서명 파일이 없다 ({os.path.basename(sig_path)})")
    sig_text = open(sig_path, encoding="ascii").read().strip()
    try:
        pub_text = base64.b64decode(conf["plugins"]["updater"]["pubkey"])
        pk = base64.b64decode(vs.minisign_lines(pub_text)[1])
        lines = vs.minisign_lines(base64.b64decode(sig_text))
        sg = base64.b64decode(lines[1])
        trusted = lines[2].split("trusted comment: ", 1)[1]
        global_sig = base64.b64decode(lines[3])
    except (KeyError, IndexError, ValueError) as e:
        die(f"{name}: 서명·공개키 꼴을 읽지 못함 ({type(e).__name__})")
    alg, key_id, sig = sg[:2], sg[2:10], sg[10:74]
    if key_id != pk[2:10]:
        die(f"{name}: 서명의 키 ID 가 앱의 업데이터 공개키와 다르다")
    data = open(path, "rb").read()
    msg = hashlib.blake2b(data).digest() if alg == b"ED" else data
    if not vs.verify(pk[10:42], msg, sig):
        die(f"{name}: 파일 서명이 맞지 않는다(다른 파일이거나 서명 뒤에 바뀜)")
    if not vs.verify(pk[10:42], sig + trusted.encode(), global_sig):
        die(f"{name}: 신뢰 주석의 전역 서명이 맞지 않는다")
    signed = vs.signed_version(trusted)
    if signed is None or signed.lstrip("v") != version:
        die(f"{name}: 서명된 판 {signed} 이 태그 판 {version} 과 다르다 — 그 판으로 다시 서명한다(sign-win.sh · build-app.sh)")
    return sig_text


def fat_archs(head):
    """Mach-O 머리 바이트 → 유니버설이면 CPU 종류 집합, 아니면 None"""
    if len(head) < 8:
        return None
    magic, count = struct.unpack(">II", head[:8])
    if magic not in (FAT_MAGIC, FAT_MAGIC_64) or not 0 < count < 16:
        return None
    size = 20 if magic == FAT_MAGIC else 32
    archs = set()
    for i in range(count):
        at = 8 + i * size
        if len(head) < at + 4:
            return None
        archs.add(struct.unpack(">I", head[at:at + 4])[0])
    return archs


def check_mac(path, binary):
    """맥 업데이트 묶음(.app.tar.gz) 안의 `<이름>.app/Contents/MacOS/<실행 파일>` 이 arm64 + x86_64 유니버설인지"""
    name = os.path.basename(path)
    if not name.endswith(".app.tar.gz"):
        die(f"{name}: 맥 업데이트 묶음(*.app.tar.gz)이 아니다")
    try:
        with tarfile.open(path, "r:gz") as tar:
            found = [m for m in tar.getmembers() if m.isfile() and re.fullmatch(r"(?:\./)?[^/]+\.app/Contents/MacOS/" + re.escape(binary), m.name)]
            if len(found) != 1:
                die(f"{name}: 묶음 안에 실행 파일 {binary} 가 하나가 아니다({len(found)}개)")
            head = tar.extractfile(found[0]).read(8 + 15 * 32)
    except (tarfile.TarError, OSError, EOFError) as e:
        die(f"{name}: 묶음을 읽지 못함 ({type(e).__name__})")
    archs = fat_archs(head)
    if not archs or not {CPU_X86_64, CPU_ARM64} <= archs:
        die(f"{name}: 실행 파일이 유니버설(arm64 + x86_64)이 아니다 — darwin-x86_64·darwin-aarch64 에 함께 실을 수 없다(build-app.sh --universal)")


def check_win(path, version):
    name = os.path.basename(path)
    if not name.endswith("-setup.exe"):
        die(f"{name}: Windows 설치 파일(*-setup.exe)이 아니다")
    if f"_{version}_" not in name:
        die(f"{name}: 파일 이름의 판이 태그 판 {version} 이 아니다")
    with open(path, "rb") as f:
        if f.read(2) != b"MZ":
            die(f"{name}: Windows 실행 파일(MZ)이 아니다")


def build(tag, repo, conf, changelog_text, mac, win, mac_sig=None, win_sig=None, pub_date=None):
    m = TAG.match(tag or "")
    if not m:
        die(f"태그 꼴(v<판>)이 아니다: {tag!r}")
    version = m.group(1)
    if conf.get("version") != version:
        die(f"태그 판 {version} 과 tauri.conf.json 판 {conf.get('version')} 이 다르다")
    check_repo(conf, repo)
    for path in (mac, win):
        if not os.path.isfile(path):
            die(f"파일이 없다: {os.path.basename(path)}")
        if not ASSET.match(os.path.basename(path)):
            die(f"첨부 이름에 쓸 수 없는 글자(공백 등)가 있다: {os.path.basename(path)!r} — 공백은 '-' 로 바꾼다")
    heads, notes = changelog_section(changelog_text, version)
    if not heads:
        die(f"CHANGELOG.md 에 {version} 절이 없다")
    if len(heads) > 1:
        die(f"CHANGELOG.md 에 {version} 절이 둘 이상이다: {heads}")
    if "준비 중" in heads[0]:
        die(f"CHANGELOG.md 절 머리에 '(준비 중)' 이 남아 있다: ## {heads[0]}")
    if not notes:
        die(f"CHANGELOG.md 의 {version} 절이 비어 있다")
    if pub_date is None:
        pub_date = datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    elif not PUB_DATE.match(pub_date):
        die(f"pub_date 꼴(YYYY-MM-DDTHH:MM:SSZ)이 아니다: {pub_date!r}")
    check_mac(mac, conf.get("mainBinaryName") or "ai-inbox")
    check_win(win, version)
    vs = load_verify()
    base = f"https://github.com/{repo}/releases/download/{tag}/"
    entry = lambda path, sig: {"url": base + os.path.basename(path), "signature": check_signature(vs, conf, path, sig or path + ".sig", version)}
    mac_entry = entry(mac, mac_sig)
    win_entry = entry(win, win_sig)
    return {
        "version": version,
        "notes": notes,
        "pub_date": pub_date,
        "platforms": {"darwin-aarch64": mac_entry, "darwin-x86_64": mac_entry, "windows-x86_64": win_entry},
    }


def main():
    ap = argparse.ArgumentParser(description="latest.json 을 만든다(서명·판·유니버설 확인)")
    ap.add_argument("--tag", required=True, help="릴리스 태그(v<판>)")
    ap.add_argument("--repo", required=True, help="릴리스를 올리는 저장소(소유자/저장소) — 앱의 업데이트 주소와 같아야 한다")
    ap.add_argument("--mac", required=True, help="맥 업데이트 묶음 *.app.tar.gz(유니버설)")
    ap.add_argument("--mac-sig", help="그 서명(기본 <묶음>.sig)")
    ap.add_argument("--win", required=True, help="Windows 설치 파일 *-setup.exe")
    ap.add_argument("--win-sig", help="그 서명(기본 <설치 파일>.sig)")
    ap.add_argument("--changelog", required=True)
    ap.add_argument("--conf", required=True, help="src-tauri/tauri.conf.json — 판·업데이터 공개키·업데이트 주소")
    ap.add_argument("--pub-date", help="게시 시각(기본: 지금, UTC)")
    ap.add_argument("--out", required=True)
    a = ap.parse_args()
    conf = json.load(open(a.conf, encoding="utf-8"))
    text = open(a.changelog, encoding="utf-8").read()
    doc = build(a.tag, a.repo, conf, text, a.mac, a.win, a.mac_sig, a.win_sig, a.pub_date)
    # 0.12.x 워크플로와 같은 꼴(들여쓰기 2 · ASCII 이스케이프)
    with open(a.out, "w", encoding="utf-8", newline="\n") as f:
        json.dump(doc, f, indent=2)
    print(json.dumps(doc, indent=2))
    print(f"latest.json 확인 끝: 판 {doc['version']} · 맥 유니버설 · 서명 2개 검증", file=sys.stderr)


if __name__ == "__main__":
    main()
