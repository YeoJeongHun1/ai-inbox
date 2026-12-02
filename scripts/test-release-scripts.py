#!/usr/bin/env python3
"""릴리스 스크립트 시험 — verify-sig.py(서명된 판)·bridge-check.py(판 없는 서명 거절·점검한 바이트 그대로 저장)·
assert-no-dev.py(운영 산출물의 개발 서버 흔적)·assert-no-paths.py(실행 파일에 남은 이 컴퓨터의 경로)·
gen-third-party.py(출하 의존성의 오픈소스 고지)·release-notes.py(릴리스 본문)·make-latest.py(업데이트 목록 latest.json)·
sign-win.sh(Windows 설치 파일 서명 — 레포의 tauri CLI 로 만든 일회용 열쇠로, CLI 가 없으면 건너뜀)·embed-selftest.py(코노티 창 자체 시험의 가짜 서버 — 앱은 띄우지 않는다).
시험용 Ed25519 열쇠로 tauri 와 같은 꼴(minisign, 미리 해시한 ED)의 서명을 만들어 돌린다. 네트워크·실제 열쇠 없음, 외부 패키지 없음.
사용: python3 scripts/test-release-scripts.py   (src-tauri/tests/release_scripts.rs 가 cargo test 에서 부른다)
"""
import base64, contextlib, hashlib, importlib.util, io, json, os, re, secrets, shutil, struct, subprocess, sys, tarfile, tempfile

sys.dont_write_bytecode = True  # 레포 안에 __pycache__ 를 남기지 않는다

HERE = os.path.dirname(os.path.abspath(__file__))


def load(name, file):
    spec = importlib.util.spec_from_file_location(name, os.path.join(HERE, file))
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


vs = load("verify_sig", "verify-sig.py")
KEY_ID = bytes([0x5C, 0x77, 0xF7, 0x25, 0xE1, 0x94, 0x12, 0x3E])
SEED = bytes([7] * 32)


def ed25519_sign(seed, msg):
    """RFC 8032 서명 — verify-sig.py 의 곡선 연산을 그대로 쓴다(시험 전용)"""
    h = hashlib.sha512(seed).digest()
    a = int.from_bytes(h[:32], "little")
    a &= (1 << 254) - 8
    a |= 1 << 254
    pub = vs.enc(vs.mul(a, vs.G))
    r = int.from_bytes(hashlib.sha512(h[32:] + msg).digest(), "little") % vs.Q
    big_r = vs.enc(vs.mul(r, vs.G))
    k = int.from_bytes(hashlib.sha512(big_r + pub + msg).digest(), "little") % vs.Q
    s = (r + k * a) % vs.Q
    return pub, big_r + s.to_bytes(32, "little")


def pubkey_b64(seed):
    pub, _ = ed25519_sign(seed, b"")
    text = "untrusted comment: minisign public key: 3E1294E125F7775C\n" + base64.b64encode(b"Ed" + KEY_ID + pub).decode() + "\n"
    return base64.b64encode(text.encode()).decode()


def signature_b64(seed, data, trusted):
    """tauri CLI 의 `.sig` 글(base64) — 파일 서명(ED: blake2b-512 를 서명) + 신뢰 주석까지 덮는 전역 서명"""
    _, sig = ed25519_sign(seed, hashlib.blake2b(data).digest())
    _, gsig = ed25519_sign(seed, sig + trusted.encode())
    text = (
        "untrusted comment: signature from tauri secret key\n"
        + base64.b64encode(b"ED" + KEY_ID + sig).decode()
        + f"\ntrusted comment: {trusted}\n"
        + base64.b64encode(gsig).decode()
        + "\n"
    )
    return base64.b64encode(text.encode()).decode()


def write_conf(dirpath, version, require):
    path = os.path.join(dirpath, "tauri.conf.json")
    updater = {"pubkey": pubkey_b64(SEED), "endpoints": ["https://example.invalid/latest.json"]}
    if require:
        updater["requireSignedVersion"] = True
    json.dump({"version": version, "plugins": {"updater": updater}}, open(path, "w"))
    return path


def trusted_for(version):
    return "timestamp:1790000000\tfile:Conoti-AI.app.tar.gz" + (f"\tversion:{version}" if version else "")


FAILS = []


def check(name, cond, detail=""):
    print(("  ok  " if cond else "  FAIL ") + name + (f" — {detail}" if detail and not cond else ""))
    if not cond:
        FAILS.append(name)


def test_verify_sig(tmp):
    print("verify-sig.py — 서명된 판")
    pkg = os.path.join(tmp, "Conoti-AI.app.tar.gz")
    open(pkg, "wb").write(b"bundle bytes for test")
    data = open(pkg, "rb").read()

    def run(conf, version_in_sig):
        sig = os.path.join(tmp, "x.sig")
        open(sig, "w").write(signature_b64(SEED, data, trusted_for(version_in_sig)))
        p = subprocess.run([sys.executable, os.path.join(HERE, "verify-sig.py"), pkg, sig, conf], capture_output=True, text=True)
        return p.returncode, p.stdout + p.stderr

    req = write_conf(tmp, "0.12.1", True)
    code, out = run(req, "0.12.1")
    check("판이 맞는 서명은 통과", code == 0, out)
    code, out = run(req, None)
    check("requireSignedVersion 인데 판이 없으면 실패", code != 0 and "version" in out, out)
    code, out = run(req, "0.12.0")
    check("서명된 판이 빌드 판과 다르면 실패", code != 0, out)
    os.remove(req)
    old = write_conf(tmp, "0.10.1", False)
    code, out = run(old, None)
    check("판을 요구하지 않는 옛 설정은 판 없는 서명도 통과(옛 판 호환)", code == 0, out)
    os.remove(old)


def bridge_doc(version, sig_of, repo="YeoJeongHun1/conoti-ai"):
    base = f"https://github.com/{repo}/releases/download/v{version}/"
    one = lambda name: {"url": base + name, "signature": sig_of(name)}
    return json.dumps(
        {
            "version": version,
            "notes": "",
            "pub_date": "2026-10-02T00:00:00Z",
            "platforms": {"darwin-aarch64": one("Conoti-AI.app.tar.gz"), "darwin-x86_64": one("Conoti-AI.app.tar.gz"), "windows-x86_64": one("Conoti-AI_setup.exe")},
        }
    ).encode()


def run_bridge(conf, fetches):
    """bridge-check.main 을 가짜 fetch(부를 때마다 다음 바이트)로 돌린다 → (종료 사유 또는 None, 출력, fetch 호출 수)"""
    bc = load("bridge_check", "bridge-check.py")
    bc.CONF = conf
    calls = []

    def fake_fetch(src):
        calls.append(src)
        return fetches[min(len(calls), len(fetches)) - 1]

    bc.fetch = fake_fetch
    out = io.StringIO()
    reason = None
    old_argv = sys.argv
    sys.argv = ["bridge-check.py", "/local/latest.json"]
    try:
        with contextlib.redirect_stdout(out):
            bc.main()
    except SystemExit as e:
        reason = str(e.code)
    finally:
        sys.argv = old_argv
    # 스크립트가 저장한 목록(출력된 명령 안의 경로)을 읽고 그 임시 폴더를 치운다
    saved = None
    for line in out.getvalue().splitlines():
        if "gh release create" in line:
            path = line.split("'")[1]
            saved = open(path, "rb").read()
            shutil.rmtree(os.path.dirname(path), ignore_errors=True)
    return reason, out.getvalue(), len(calls), saved


def test_bridge_check(tmp):
    print("bridge-check.py — 판 없는 서명 거절 · 점검한 목록 그대로 저장")
    conf = write_conf(tmp, "0.12.0", True)
    good = bridge_doc("0.12.0", lambda n: signature_b64(SEED, b"asset " + n.encode(), trusted_for("0.12.0")))
    reason, out, _, saved = run_bridge(conf, [good])
    check("판이 적힌 서명 목록은 통과", reason is None and "통과" in out and saved == good, f"{reason} {out}")

    no_version = bridge_doc("0.12.0", lambda n: signature_b64(SEED, b"asset", trusted_for(None)))
    reason, out, _, saved = run_bridge(conf, [no_version])
    check("신뢰 주석에 판이 없는 서명은 거절", reason is not None and "판" in reason and saved is None, f"{reason} {out}")

    other = bridge_doc("0.12.0", lambda n: signature_b64(SEED, b"asset", trusted_for("0.10.1")))
    reason, _, _, _ = run_bridge(conf, [other])
    check("서명된 판 ≠ 목록의 판은 거절", reason is not None, str(reason))

    def forged(n):
        # 신뢰 주석만 바꿔치기(전역 서명은 원래 주석의 것) — 받지 않아도 전역 서명으로 잡는다
        text = base64.b64decode(signature_b64(SEED, b"asset", trusted_for("0.10.1"))).decode().replace("version:0.10.1", "version:0.12.0")
        return base64.b64encode(text.encode()).decode()

    reason, _, _, _ = run_bridge(conf, [bridge_doc("0.12.0", forged)])
    check("전역 서명이 덮지 않는 신뢰 주석(판 위조)은 거절", reason is not None, str(reason))

    # TOCTOU: 점검한 뒤 다시 내려받으면 다른 목록(예: 그새 바뀐 릴리스)이 저장될 수 있었다 — 점검한 바이트 그대로여야 한다
    swapped = bridge_doc("0.12.0", lambda n: signature_b64(SEED, b"swapped", trusted_for("0.12.0")), repo="someone/else")
    reason, out, calls, saved = run_bridge(conf, [good, swapped])
    check("저장한 목록 = 점검한 바이트(다시 받지 않는다)", reason is None and saved == good and calls == 1, f"calls={calls} same={saved == good}")
    os.remove(conf)


def test_assert_no_dev(tmp):
    """assert-no-dev.py — 운영 산출물의 개발 서버 흔적(주소·화면 문구·개발 허가증 키·개발 키 파일)을 UTF-8·JS 이스케이프·UTF-16 꼴로 잡고,
    빈 검사(없는 경로)로 통과하지 않으며, --expect-dev 는 거꾸로 개발 서버 주소가 있어야 통과한다"""
    nd = load("assert_no_dev", "assert-no-dev.py")
    items = dict()
    for label, value in nd.needles():
        items.setdefault(label, value)
    host = items["개발 서버 주소(DEV_HOST)"]
    check("소스에서 표식 8종을 읽는다", len(items) == 8 and "." in host, str(list(items)))
    check("직접 연결 STUN 주소는 stun: 꼴", items["직접 연결 STUN 주소(STUN_PROD)"].startswith("stun:"), str(list(items)))
    check("webrtc 크레이트 표식은 판 번호까지", re.match(r"^webrtc-\d+\.\d+", items["직접 연결 webrtc 크레이트"]) is not None, str(list(items)))
    check("자체 시험 표식은 환경 변수 이름", items["코노티 창 자체 시험 표식(SELFTEST_ENV)"].startswith("AI_INBOX_"), str(list(items)))
    script = os.path.join(HERE, "assert-no-dev.py")

    def run(*args):
        r = subprocess.run([sys.executable, script, *args], capture_output=True, text=True, env={**os.environ, "PYTHONDONTWRITEBYTECODE": "1"})
        return r.returncode

    clean = os.path.join(tmp, "clean")
    os.makedirs(os.path.join(clean, "assets"))
    with open(os.path.join(clean, "assets", "a.js"), "w", encoding="utf-8") as f:
        f.write('const s = "코노티 (conoti.app)"; const d = "device";')
    with open(os.path.join(clean, "bin"), "wb") as f:
        f.write(b"\x00prod conoti.app\x00")
    check("깨끗한 산출물은 통과", run(clean) == 0)
    check("깨끗한 산출물에 --expect-dev 는 실패(개발 기능이 빠진 내부 빌드)", run("--expect-dev", clean) == 1)
    check("없는 경로는 통과가 아니다(종료 2)", run(os.path.join(tmp, "nope", "*.app")) == 2)
    empty = os.path.join(tmp, "empty")
    os.makedirs(empty)
    check("빈 폴더는 통과가 아니다(종료 2)", run(empty) == 2)
    cases = [
        ("주소 UTF-8", host.encode()),
        ("화면 문구 UTF-8", "<option>개발 서버</option>".encode()),
        ("화면 문구 JS 이스케이프", b"\\uac1c\\ubc1c \\uc11c\\ubc84"),
        ("주소 UTF-16LE", host.encode("utf-16-le")),
        ("개발 허가증 공개키", items["개발 허가증 공개키(DEV_SERVER_KEYS)"].encode()),
        ("개발 키 파일 이름", items["개발 키 파일 이름(DEV_KEY_FILE)"].encode()),
        ("코노티 창 자체 시험 표식", (items["코노티 창 자체 시험 표식(SELFTEST_ENV)"] + "_URL").encode()),
        ("코노티 창 웹 스모크 표식", ("ss.getItem(" + json.dumps(items["코노티 창 웹 스모크 표식(SMOKE_KEY)"]) + ")").encode()),
        ("직접 연결 STUN 주소", items["직접 연결 STUN 주소(STUN_PROD)"].encode()),
        ("직접 연결 STUN 주소 UTF-16LE", items["직접 연결 STUN 주소(STUN_PROD)"].encode("utf-16-le")),
        ("webrtc 크레이트 경로(패닉 위치 글)", ("/Users/x/.cargo/registry/src/index/" + items["직접 연결 webrtc 크레이트"] + "/src/peer_connection/mod.rs").encode()),
    ]
    for i, (name, blob) in enumerate(cases):
        d = os.path.join(tmp, f"dirty{i}")
        os.makedirs(d)
        with open(os.path.join(d, "x.bin"), "wb") as f:
            f.write(b"head" + blob + b"tail")
        check(f"흔적을 잡는다: {name}", run(clean, d) == 1)
    check("개발 빌드 산출물에 --expect-dev 는 통과", run("--expect-dev", os.path.join(tmp, "dirty0")) == 0)
    # --expect-p2p(내부 시험 빌드 --p2p 확인): 직접 연결 흔적이 있어야 통과 — 공개 판정(플래그 없음)은 위 그대로 실패
    idx = {name: i for i, (name, _) in enumerate(cases)}
    stun_dir = os.path.join(tmp, f"dirty{idx['직접 연결 STUN 주소']}")
    crate_dir = os.path.join(tmp, f"dirty{idx['webrtc 크레이트 경로(패닉 위치 글)']}")
    check("깨끗한 산출물에 --expect-p2p 는 실패(직접 연결 기능이 빠진 빌드)", run("--expect-p2p", clean) == 1)
    check("개발 서버만 든 산출물에 --expect-p2p 는 실패", run("--expect-p2p", os.path.join(tmp, "dirty0")) == 1)
    check("STUN 주소가 든 산출물에 --expect-p2p 는 통과", run("--expect-p2p", stun_dir) == 0)
    check("webrtc 크레이트 경로가 든 산출물에 --expect-p2p 는 통과", run("--expect-p2p", crate_dir) == 0)
    check("--expect-dev --expect-p2p 는 둘 다 있어야 통과", run("--expect-dev", "--expect-p2p", stun_dir) == 1 and run("--expect-dev", "--expect-p2p", stun_dir, os.path.join(tmp, "dirty0")) == 0)
    check("직접 연결 흔적은 공개 판정에서 여전히 실패", run(stun_dir) == 1 and run(crate_dir) == 1)

    # Windows 러너처럼 콘솔 인코딩이 cp1252 이고 UTF-8 모드가 꺼져 있어도 한국어 안내를 찍다 죽지 않는다(종료 코드가 판정 그대로)
    win = {**os.environ, "PYTHONDONTWRITEBYTECODE": "1", "PYTHONIOENCODING": "cp1252", "PYTHONUTF8": "0"}
    for args, want in (([clean], 0), ([clean, os.path.join(tmp, "dirty1")], 1), ([os.path.join(tmp, "nope")], 2)):
        r = subprocess.run([sys.executable, script, *args], capture_output=True, env=win)
        out = (r.stdout + r.stderr).decode("utf-8", "replace")
        check(f"cp1252 콘솔에서도 판정 그대로(종료 {want})", r.returncode == want and "UnicodeEncodeError" not in out, out[-300:])
        check(f"cp1252 콘솔에서도 한국어 안내가 UTF-8 로(종료 {want})", "개발 흔적" in out or "없는 경로" in out, out[-300:])


def test_assert_no_paths(tmp):
    """assert-no-paths.py — 홈·레포 경로를 UTF-8·UTF-16LE 꼴로 잡고, 폴더(.app)는 안의 파일을 모두 보며,
    빈 검사(없는 경로·빈 폴더)·짧은 경로·잘못 부름은 통과가 아니다(종료 2)"""
    script = os.path.join(HERE, "assert-no-paths.py")
    home = "/Users/someone"

    def run(*args):
        r = subprocess.run([sys.executable, script, *args], capture_output=True, text=True, encoding="utf-8",
                           env={**os.environ, "PYTHONDONTWRITEBYTECODE": "1"})
        return r.returncode, r.stdout + r.stderr

    app = os.path.join(tmp, "paths", "X.app", "Contents", "MacOS")
    os.makedirs(app)
    clean = os.path.join(app, "bin")
    with open(clean, "wb") as f:
        f.write(b"\x00/home/.cargo/registry/src/x.rs\x00/build/src/main.rs\x00/Users/\x00")
    check("경로 없는 실행 파일은 통과", run(home, "--", clean)[0] == 0)
    check("폴더(.app)도 통과 · 끝의 / 는 무시", run(home + "/", "/opt/repo", "--", os.path.join(tmp, "paths", "X.app"))[0] == 0)
    for i, (name, blob) in enumerate([
        ("홈 경로 UTF-8", (home + "/.cargo/registry/src/a.rs").encode()),
        ("홈 경로 UTF-16LE", home.encode("utf-16-le")),
        ("레포 경로", b"/opt/repo/src-tauri/src/main.rs"),
    ]):
        d = os.path.join(tmp, f"pathdirty{i}", "Y.app", "Contents", "Resources")
        os.makedirs(d)
        with open(os.path.join(d, "x.bin"), "wb") as f:
            f.write(b"head\x00" + blob + b"\x00tail")
        code, text = run(home, "/opt/repo", "--", os.path.join(tmp, f"pathdirty{i}", "Y.app"))
        check(f"경로를 잡는다: {name}", code == 1 and "x.bin" in text, text[-300:])
    check("없는 경로는 통과가 아니다(종료 2)", run(home, "--", os.path.join(tmp, "nope"))[0] == 2)
    empty = os.path.join(tmp, "pathempty")
    os.makedirs(empty)
    check("빈 폴더는 통과가 아니다(종료 2)", run(home, "--", empty)[0] == 2)
    check("너무 짧은 경로는 판정하지 않는다(종료 2)", run("/", "--", clean)[0] == 2)
    check("-- 없이 부르면 종료 2", run(home, clean)[0] == 2)


def fake_crate(root, name, version, files):
    d = os.path.join(root, f"{name}-{version}")
    os.makedirs(d)
    with open(os.path.join(d, "Cargo.toml"), "w") as f:
        f.write(f'[package]\nname = "{name}"\nversion = "{version}"\n')
    for n, text in files.items():
        with open(os.path.join(d, n), "w", encoding="utf-8") as f:
            f.write(text)
    return os.path.join(d, "Cargo.toml")


def test_gen_third_party(tmp):
    """gen-third-party.py — 대상별 트리의 합집합만(이 앱·개발 전용 제외) · 라이선스 파일 그대로(같은 본문 한 번) ·
    파일 없는 패키지는 SPDX 표준 본문으로 채워 표시 · GPL 계열은 고를 수 있을 때만 통과 · 경로가 글에 새지 않는다"""
    g = load("gen_third_party", "gen-third-party.py")
    # SPDX 식별식
    check("식: OR 은 앞 선택지", g.choose(g.parse_spdx("MIT OR Apache-2.0")) == ["MIT"])
    check("식: 괄호·AND", g.choose(g.parse_spdx("(MIT OR Apache-2.0) AND Unicode-3.0")) == ["MIT", "Unicode-3.0"])
    check("식: 옛 꼴 A/B = OR", g.choose(g.parse_spdx("MIT/Apache-2.0")) == ["MIT"] and g.norm_expr("MIT/Apache-2.0") == "MIT OR Apache-2.0")
    check("식: WITH 예외", g.choose(g.parse_spdx("Apache-2.0 WITH LLVM-exception OR MIT")) == ["Apache-2.0"])
    check("식: GPL 을 피할 수 있으면 고른다", g.choose(g.parse_spdx("GPL-2.0-or-later OR MIT")) == ["MIT"])
    for e in ("GPL-3.0-only", "LGPL-2.1-or-later", "AGPL-3.0", "MIT AND GPL-2.0", "GPL-2.0+"):
        check(f"식: 피할 수 없는 GPL 계열({e})", g.choose(g.parse_spdx(e)) is None)
    for bad in ("", "MIT OR", "(MIT", "MIT Apache-2.0", "MIT WITH"):
        try:
            g.parse_spdx(bad)
            check(f"식: 깨진 식은 거절({bad!r})", False)
        except ValueError:
            check(f"식: 깨진 식은 거절({bad!r})", True)

    reg = os.path.join(tmp, "registry")
    os.makedirs(reg)
    apache = "Apache License\nVersion 2.0, January 2004\n\n(c) You must retain, in the Source form of any Derivative Works\n\nCopyright [yyyy] [name of copyright owner]\n"
    fence = "MIT License\n\nCopyright (c) 2021 Fence Person\n\n```\ncode in license\n```\n"
    pkgs = [
        ("alpha", "1.0.0", "MIT OR Apache-2.0", {"LICENSE-MIT": "MIT License\n\nCopyright (c) 2020 Alpha Person\n", "LICENSE-APACHE": apache}, []),
        ("beta", "0.1.0", "Apache-2.0", {"LICENSE": apache, "NOTICE": "Beta\nCopyright 2019 Beta Corp.\n"}, []),
        ("nofile", "0.2.0", "MIT", {}, ["No File <nofile@example.invalid>"]),
        ("mpl", "2.0.0", "MPL-2.0", {"LICENSE": "Mozilla Public License Version 2.0\n"}, []),
        ("dualgpl", "1.0.0", "MIT OR GPL-2.0-or-later", {"LICENSE": "MIT License\n\nCopyright (c) 2018 Dual\n"}, []),
        ("legacy", "0.3.0", "MIT/Apache-2.0", {"license.txt": fence, "license.rs": "not a license"}, []),
        ("winonly", "1.0.0", "Zlib", {"LICENSE.md": "zlib License\n\nCopyright (c) 2022 Win\n"}, []),
        ("devonly", "1.0.0", "MIT", {"LICENSE": "dev"}, []),
    ]
    metadata = {"packages": []}
    for name, ver, lic, files, authors in pkgs:
        manifest = fake_crate(reg, name, ver, files)
        metadata["packages"].append({"name": name, "version": ver, "license": lic, "license_file": None, "authors": authors,
                                     "repository": f"https://example.invalid/{name}", "source": "registry+https://example.invalid/index",
                                     "manifest_path": manifest})
    app_dir = os.path.join(tmp, "app", "src-tauri")
    # 이 앱 자신 — 0.12.0 부터 SPDX 식별자 없이 license-file(ELD 이용 조건)이라 라이선스 판정에 들어가면 멈춘다(경로 패키지라 빠져야 한다)
    metadata["packages"].append({"name": "ai-inbox", "version": "0.12.0", "license": None, "license_file": os.path.join(app_dir, "..", "LICENSE"),
                                 "source": None, "manifest_path": os.path.join(app_dir, "Cargo.toml")})
    mac = f"ai-inbox v0.12.0 ({app_dir})\nalpha v1.0.0\nbeta v0.1.0\nnofile v0.2.0\nmpl v2.0.0\nalpha v1.0.0 (*)\ndualgpl v1.0.0\nlegacy v0.3.0\n"
    win = f"ai-inbox v0.12.0 ({app_dir})\nalpha v1.0.0\nwinonly v1.0.0\n"
    trees = {"aarch64-apple-darwin": mac, "x86_64-apple-darwin": mac, "x86_64-pc-windows-msvc": win}

    npm_root = os.path.join(tmp, "app")
    lock = {"lockfileVersion": 3, "packages": {
        "": {"name": "app"},
        "node_modules/react": {"version": "19.0.0", "license": "MIT"},
        "node_modules/vite": {"version": "7.0.0", "license": "MIT", "dev": True},
        "node_modules/a/node_modules/b": {"version": "1.2.3", "license": "ISC"},
        "node_modules/a": {"version": "2.0.0", "license": "MIT"},
    }}
    for key, info, files in (
        ("node_modules/react", {"name": "react", "author": "React Team <r@example.invalid>"}, {"LICENSE": "MIT License\n\nCopyright (c) Meta Platforms, Inc. and affiliates.\n"}),
        ("node_modules/a", {"name": "a"}, {"LICENSE": "MIT License\n\nCopyright (c) 2015 A\n"}),
        ("node_modules/a/node_modules/b", {"name": "b"}, {}),
    ):
        d = os.path.join(npm_root, *key.split("/"))
        os.makedirs(d, exist_ok=True)
        with open(os.path.join(d, "package.json"), "w") as f:
            json.dump(info, f)
        for n, t in files.items():
            with open(os.path.join(d, n), "w") as f:
                f.write(t)
    with open(os.path.join(npm_root, "package-lock.json"), "w") as f:
        json.dump(lock, f)
    # 레포에 복사해 둔 외부 코드(VENDORED 표의 파일 — IDE 확장 vendor/)
    vend = os.path.join(npm_root, "ide", "vscode", "vendor")
    os.makedirs(vend)
    for n, t in (("xterm-headless.js", "/* headless */"), ("addon-unicode11.js", "/* unicode11 */"),
                 ("LICENSE-xterm.txt", "Copyright (c) 2019, The xterm.js authors (https://github.com/xtermjs/xterm.js)\n\nPermission is hereby granted, free of charge\n")):
        with open(os.path.join(vend, n), "w") as f:
            f.write(t)

    doc, stats, problems = g.generate(trees, metadata, npm_root, "0.12.0", home=tmp)
    check("고지: 문제 없음", not problems and doc is not None, str(problems))
    doc = doc or ""
    check("고지: 대상 합집합(Windows 전용 포함) · 이 앱·개발 전용 제외", stats["crates"] == 7 and "| crate | winonly |" in doc
          and "devonly" not in doc and "| crate | ai-inbox |" not in doc, str(stats))
    check("고지: npm 은 개발용 제외 · 중첩 폴더 이름", stats["npm"] == 3 and "| npm | b | 1.2.3 |" in doc and "vite" not in doc, str(stats))
    check("고지: 파일 없는 패키지는 표준 본문 + 표시", "crate:nofile 0.2.0" in stats["filled"] and "npm:b 1.2.3" in stats["filled"]
          and "(표준 본문)" in doc and "SPDX MIT" in doc, str(stats["filled"]))
    check("고지: 저작자는 메일 없이", "저작자(패키지 정보): No File" in doc and "nofile@example.invalid" not in doc)
    check("고지: 같은 본문은 한 번", doc.count("Version 2.0, January 2004") == 1)
    head = doc.split("## 라이선스 본문")[0]
    check("고지: 저작권 줄 — 조항 번호·자리표시는 아님", "Copyright (c) 2020 Alpha Person" in head and "Copyright 2019 Beta Corp." in head
          and "You must retain" not in head and "[yyyy]" not in head)
    check("고지: 옛 꼴 식은 정리 · 코드 파일은 본문 아님", "| legacy | 0.3.0 | MIT OR Apache-2.0 |" in doc and "not a license" not in doc)
    check("고지: 본문 속 ``` 은 더 긴 울타리로", "````text\n" + fence.strip("\n") + "\n````" in doc)
    check("고지: GPL 은 고를 수 있을 때만 · MPL 은 원본 안내", stats["gpl_required"] == [] and stats["gpl_optional"] == ["dualgpl 1.0.0"]
          and stats["mpl_required"] == ["mpl 2.0.0"] and "수정 없이" in doc and "https://crates.io/crates/mpl/2.0.0" in doc, str(stats))
    mpl_part = doc.split(g.MPL_HEAD + "\n", 1)[-1].split("\n## ", 1)[0] if g.MPL_HEAD in doc else ""
    check("고지: MPL-2.0 절 — 고를 수밖에 없는 것만 · 원본 주소", "- `mpl` 2.0.0 — <https://crates.io/crates/mpl/2.0.0>" in mpl_part
          and "alpha" not in mpl_part and "Mozilla Public License 2.0" in mpl_part, mpl_part)
    check("고지: 이 컴퓨터의 경로가 글에 없다", tmp not in doc and reg not in doc)
    check("고지: 복사해 둔 xterm 두 개 — 이름·판·MIT·저작권 줄·본문 한 번", stats["vendored"] == 2
          and "| vendored | @xterm/headless | 6.0.0 | MIT |" in doc and "| vendored | @xterm/addon-unicode11 | 0.9.0 | MIT |" in doc
          and "Copyright (c) 2019, The xterm.js authors" in doc.split("## 라이선스 본문")[0] and doc.split("## 라이선스 본문")[-1].count("The xterm.js authors") == 1
          and "https://www.npmjs.com/package/@xterm/headless/v/6.0.0" in doc, str(stats))
    # 표에 없는 복사본 · 표의 파일이 없음 → 멈춤
    extra = os.path.join(vend, "other-lib.js")
    with open(extra, "w") as f:
        f.write("x")
    doc3, _, problems3 = g.generate(trees, metadata, npm_root, "0.12.0", home=tmp)
    check("고지: 멈춤 — 표에 없는 복사본", doc3 is None and any("other-lib.js" in p for p in problems3), str(problems3))
    os.remove(extra)
    os.rename(os.path.join(vend, "addon-unicode11.js"), os.path.join(tmp, "moved.js"))
    doc4, _, problems4 = g.generate(trees, metadata, npm_root, "0.12.0", home=tmp)
    check("고지: 멈춤 — 표의 파일이 없음", doc4 is None and any("addon-unicode11.js" in p for p in problems4), str(problems4))
    os.rename(os.path.join(tmp, "moved.js"), os.path.join(vend, "addon-unicode11.js"))
    # 실제 레포의 표가 실제 vendor 폴더와 맞는다(새 파일을 넣고 표를 잊으면 여기서 잡는다)
    _, real_problems = g.vendored_packages(os.path.dirname(HERE))
    check("고지: 레포의 VENDORED 표 = ide/vscode/vendor", not real_problems, str(real_problems))

    # 멈추는 경우 — 피할 수 없는 GPL · 라이선스 모름 · 채울 표준 본문 없음
    for name, lic, files, want in (
        ("gplonly", "GPL-3.0-only", {"COPYING": "GNU GENERAL PUBLIC LICENSE"}, "GPL 계열"),
        ("nolic", None, {}, "알 수 없다"),
        ("oddlic", "Foo-1.0", {}, "표준 본문도 없다"),
    ):
        md = json.loads(json.dumps(metadata))
        md["packages"].append({"name": name, "version": "1.0.0", "license": lic, "license_file": None, "authors": [],
                               "source": "registry+https://example.invalid/index", "manifest_path": fake_crate(reg, name, "1.0.0", files)})
        t = dict(trees)
        t["x86_64-pc-windows-msvc"] = win + f"{name} v1.0.0\n"
        doc2, _, problems2 = g.generate(t, md, npm_root, "0.12.0", home=tmp)
        check(f"고지: 멈춤 — {name}", doc2 is None and any(want in p for p in problems2), str(problems2))
    try:
        g.parse_tree("이상한 줄\n")
        check("고지: 모르는 트리 줄은 멈춤", False)
    except SystemExit:
        check("고지: 모르는 트리 줄은 멈춤", True)
    return doc


def test_release_notes(tmp, notices):
    """release-notes.py — 릴리스 본문만으로 설치·첫 실행(Gatekeeper·SmartScreen)·파일 확인(SHA256SUMS·.sig·공개키)·이용 조건(릴리스 저장소의
    TERMS.md)·오픈소스 고지(고지 파일의 MPL-2.0 절 그대로)를 알 수 있다(README 를 가리키지 않고, 쓸 수 없는 출처 증명 명령을 안내하지 않는다).
    notices = 위 gen-third-party 시험이 지은 고지(두 스크립트가 같은 절 꼴을 쓰는지까지 본다)"""
    rn = load("release_notes", "release-notes.py")
    repo = "Example-Owner/example-release"
    conf = {"version": "0.12.0", "productName": "Conoti AI", "plugins": {"updater": {
        "pubkey": pubkey_b64(SEED), "endpoints": [f"https://github.com/{repo}/releases/latest/download/latest.json"]}}}
    key = base64.b64decode(pubkey_b64(SEED)).decode().splitlines()[1]
    log = "# CHANGELOG\n\n## 0.12.0 (2026-10-06)\n\n- 새 기능 하나\n\n## 0.11.0\n\n- 옛 기능\n"
    body = rn.build("v0.12.0", log, conf, repo, notices)
    for want in ("새 기능 하나", "Conoti-AI_0.12.0_universal.dmg", "Conoti-AI_0.12.0_x64-setup.exe", "개인정보 보호 및 보안", "그래도 열기",
                 "SmartScreen", "추가 정보", "**실행**", "SHA256SUMS.txt", "shasum -a 256 -c", "Get-FileHash", ".sig", "minisign -Vm",
                 f"-P {key}", "THIRD-PARTY-NOTICES.md", "Open Anyway", "Run anyway",
                 "### 이용 조건", f"[이용 조건](https://github.com/{repo}/blob/main/TERMS.md)", f"[terms of use](https://github.com/{repo}/blob/main/TERMS.md)",
                 "개인·업무 용도 모두 무료", "변경 없이 배포", "### 오픈소스 고지", "권리를 줄이지 않습니다",
                 "MPL-2.0", "수정 없이 사용", "| mpl | 2.0.0 | https://crates.io/crates/mpl/2.0.0 |", "MPL-2.0 components (mpl 2.0.0)"):
        check(f"본문: {want}", want in body)
    for bad in ("옛 기능", "README", "attestation verify", "--owner", "| alpha |", "MIT License", ".msi", "MSI"):
        check(f"본문에 없음: {bad}", bad not in body)
    # MPL-2.0 구성 요소가 없으면 그 표·문장 없이 고지 안내만
    plain = rn.build("v0.12.0", log, conf, repo, notices.split(rn.MPL_HEAD, 1)[0])
    check("본문: MPL-2.0 없으면 표 없음", "THIRD-PARTY-NOTICES.md" in plain and "| 구성요소 |" not in plain and "MPL-2.0 components" not in plain)
    other = json.loads(json.dumps(conf))
    other["plugins"]["updater"]["endpoints"] = ["https://github.com/Example-Owner/other/releases/latest/download/latest.json"]
    broken = notices.replace("- `mpl` 2.0.0 — <https://crates.io/crates/mpl/2.0.0>", "- mpl 2.0.0 (주소 없음)")
    for args, why in ((("v0.13.0", log, conf, repo, notices), "판 불일치"), (("v0.12.0", "## 0.11.0\n- x\n", conf, repo, notices), "절 없음"),
                      (("v0.12.0", log, other, repo, notices), "업데이트 주소와 다른 저장소"), (("v0.12.0", log, conf, "not a repo", notices), "저장소 이름 꼴"),
                      (("v0.12.0", log, conf, repo, "# 다른 파일\n"), "고지 파일 아님"), (("v0.12.0", log, conf, repo, broken), "MPL 줄 꼴"),
                      (("v0.12.0", log.replace("## 0.12.0 (2026-10-06)", "## 0.12.0 (준비 중)"), conf, repo, notices), "절 머리에 (준비 중)")):
        try:
            rn.build(*args)
            check(f"본문: 멈춤 — {why}", False)
        except SystemExit:
            check(f"본문: 멈춤 — {why}", True)


def mach_fat(cpus):
    """Mach-O 유니버설 머리(fat_arch 32비트 표) — cpus 가 하나면 얇은 64비트 머리"""
    if len(cpus) == 1:
        return struct.pack("<II", 0xFEEDFACF, cpus[0]) + b"\x00" * 64
    head = struct.pack(">II", 0xCAFEBABE, len(cpus))
    for i, cpu in enumerate(cpus):
        head += struct.pack(">IIIII", cpu, 0, 4096 * (i + 1), 1024, 12)
    return head + b"\x00" * 64


def fake_mac_bundle(path, cpus, product="Conoti AI", binary="ai-inbox"):
    """tauri 업데이트 묶음 꼴(`<제품>.app/…` 을 담은 tar.gz) — 실행 파일 머리만 진짜 꼴"""
    with tarfile.open(path, "w:gz") as tar:
        for name, data in ((f"{product}.app/Contents/MacOS/{binary}", mach_fat(cpus)),
                           (f"{product}.app/Contents/Info.plist", b"<plist/>")):
            info = tarfile.TarInfo(name)
            info.size = len(data)
            tar.addfile(info, io.BytesIO(data))


ARM64, X86_64 = 0x0100000C, 0x01000007


def test_make_latest(tmp):
    """make-latest.py — 0.12.x 워크플로와 같은 꼴의 latest.json, 서명 검증 · 서명된 판 = 태그 판 · 맥 묶음 universal · 첨부 이름 · CHANGELOG 절"""
    print("make-latest.py — latest.json")
    ml = load("make_latest", "make-latest.py")
    repo = "Example-Owner/example-release"
    d = os.path.join(tmp, "latest")
    os.makedirs(d)
    conf = {"version": "0.13.0", "productName": "Conoti AI", "mainBinaryName": "ai-inbox", "plugins": {"updater": {
        "pubkey": pubkey_b64(SEED), "endpoints": [f"https://github.com/{repo}/releases/latest/download/latest.json"], "requireSignedVersion": True}}}
    log = "# 바뀐 점\n\n## 0.13.0 (2026-10-09)\n\n- 새 판 기능\n\n## 0.12.1\n\n- 옛 판\n"
    mac = os.path.join(d, "Conoti-AI.app.tar.gz")
    win = os.path.join(d, "Conoti-AI_0.13.0_x64-setup.exe")

    def make(cpus=(ARM64, X86_64), mac_ver="0.13.0", win_ver="0.13.0", seed=SEED):
        fake_mac_bundle(mac, list(cpus))
        open(win, "wb").write(b"MZ installer bytes")
        for path, ver in ((mac, mac_ver), (win, win_ver)):
            data = open(path, "rb").read()
            open(path + ".sig", "w").write(signature_b64(seed, data, f"timestamp:1790000000\tfile:{os.path.basename(path)}\tversion:{ver}"))

    def refused(why, *args, **kw):
        try:
            ml.build(*args, **kw)
            check(f"latest.json: 멈춤 — {why}", False)
        except SystemExit as e:
            check(f"latest.json: 멈춤 — {why}", True)
            return str(e)
        return ""

    make()
    doc = ml.build("v0.13.0", repo, conf, log, mac, win, pub_date="2026-10-09T00:00:00Z")
    base = f"https://github.com/{repo}/releases/download/v0.13.0/"
    check("latest.json: 꼴(0.12.x 워크플로와 같은 키·순서)", list(doc) == ["version", "notes", "pub_date", "platforms"]
          and list(doc["platforms"]) == ["darwin-aarch64", "darwin-x86_64", "windows-x86_64"], str(doc))
    check("latest.json: 판·절·게시 시각", doc["version"] == "0.13.0" and doc["notes"] == "- 새 판 기능" and doc["pub_date"] == "2026-10-09T00:00:00Z", str(doc))
    check("latest.json: 주소 = 릴리스 저장소의 그 태그", doc["platforms"]["darwin-x86_64"]["url"] == base + "Conoti-AI.app.tar.gz"
          and doc["platforms"]["windows-x86_64"]["url"] == base + "Conoti-AI_0.13.0_x64-setup.exe")
    check("latest.json: 서명 = .sig 글 그대로", doc["platforms"]["darwin-aarch64"]["signature"] == open(mac + ".sig").read().strip()
          and doc["platforms"]["windows-x86_64"]["signature"] == open(win + ".sig").read().strip())

    # 명령줄 — 파일로 쓰고 같은 목록
    out = os.path.join(d, "latest.json")
    r = subprocess.run([sys.executable, os.path.join(HERE, "make-latest.py"), "--tag", "v0.13.0", "--repo", repo, "--mac", mac, "--win", win,
                        "--changelog", write_text(d, "CHANGELOG.md", log), "--conf", write_text(d, "tauri.conf.json", json.dumps(conf)),
                        "--pub-date", "2026-10-09T00:00:00Z", "--out", out], capture_output=True, text=True)
    check("latest.json: 명령줄로 쓴 파일 = 함수 결과", r.returncode == 0 and json.load(open(out)) == doc, r.stdout[-300:] + r.stderr[-300:])

    make(win_ver="0.12.1")
    why = refused("서명된 판 ≠ 태그 판(Windows)", "v0.13.0", repo, conf, log, mac, win)
    check("latest.json: 판 불일치 사유", "서명된 판" in why, why)
    make(mac_ver="0.12.1")
    refused("서명된 판 ≠ 태그 판(맥)", "v0.13.0", repo, conf, log, mac, win)
    make(cpus=(ARM64,))
    why = refused("맥 묶음이 universal 아님(arm64 하나)", "v0.13.0", repo, conf, log, mac, win)
    check("latest.json: universal 사유", "유니버설" in why, why)
    make(cpus=(ARM64, 0x00000012))
    refused("universal 이지만 x86_64 없음", "v0.13.0", repo, conf, log, mac, win)
    make(seed=bytes([9] * 32))
    refused("다른 열쇠의 서명", "v0.13.0", repo, conf, log, mac, win)
    make()
    open(win, "ab").write(b"tampered")
    refused("서명 뒤에 바뀐 파일", "v0.13.0", repo, conf, log, mac, win)
    make()
    os.remove(win + ".sig")
    refused("서명 파일 없음", "v0.13.0", repo, conf, log, mac, win)
    make()
    spaced = os.path.join(d, "Conoti AI_0.13.0_x64-setup.exe")
    shutil.copy(win, spaced)
    shutil.copy(win + ".sig", spaced + ".sig")
    refused("첨부 이름에 공백", "v0.13.0", repo, conf, log, mac, spaced)
    refused("태그 판 ≠ 설정 판", "v0.13.1", repo, conf, log, mac, win)
    refused("업데이트 주소와 다른 저장소", "v0.13.0", "Example-Owner/other", conf, log, mac, win)
    refused("CHANGELOG 절 없음", "v0.13.0", repo, conf, "## 0.12.1\n- x\n", mac, win)
    refused("CHANGELOG 절 머리에 (준비 중)", "v0.13.0", repo, conf, log.replace("(2026-10-09)", "(준비 중)"), mac, win)
    refused("태그 꼴 아님", "0.13.0", repo, conf, log, mac, win)
    other_win = os.path.join(d, "Conoti-AI_0.12.1_x64-setup.exe")
    shutil.copy(win, other_win)
    shutil.copy(win + ".sig", other_win + ".sig")
    refused("설치 파일 이름의 판이 태그 판 아님", "v0.13.0", repo, conf, log, mac, other_win)


def write_text(d, name, text):
    path = os.path.join(d, name)
    with open(path, "w", encoding="utf-8") as f:
        f.write(text)
    return path


def test_sign_win(tmp):
    """sign-win.sh — 레포의 tauri CLI 로 만든 일회용 열쇠로 실제 서명: 검사(개발 흔적·경로) → 서명(--app-version) → 검증 · 이름 공백 → '-' ·
    값(암호·개인키)을 찍지 않음 · 판 불일치·흔적·경로·열쇠 없음·넓은 권한·틀린 암호면 서명 파일을 남기지 않는다.
    그 서명으로 make-latest.py 까지(파이썬 검증기와 tauri 서명이 맞는지)"""
    print("sign-win.sh — Windows 설치 파일 서명")
    root = os.path.dirname(HERE)
    tauri = os.path.join(root, "node_modules", ".bin", "tauri")
    if not os.access(tauri, os.X_OK) or shutil.which("bash") is None:
        print("  건너뜀 — 레포에 tauri CLI 가 없다(npm ci 뒤에 돈다)")
        return
    d = os.path.join(tmp, "signwin")
    keys = os.path.join(d, "secrets")
    os.makedirs(keys)
    password = "pw-" + secrets.token_hex(12)
    key = os.path.join(keys, "updater.key")
    r = subprocess.run([tauri, "signer", "generate", "--ci", "-w", key, "-p", password], capture_output=True, text=True)
    if r.returncode != 0:
        check("일회용 열쇠 만들기", False, r.stderr[-300:])
        return
    write_text(keys, "updater.password", password)
    for f in ("updater.key", "updater.password"):
        os.chmod(os.path.join(keys, f), 0o600)
    key_text = open(key).read().strip()
    repo = "Example-Owner/example-release"
    conf = {"version": "0.13.0", "productName": "Conoti AI", "mainBinaryName": "ai-inbox", "plugins": {"updater": {
        "pubkey": open(key + ".pub").read().strip(), "endpoints": [f"https://github.com/{repo}/releases/latest/download/latest.json"],
        "requireSignedVersion": True}}}
    conf_path = write_text(d, "tauri.conf.json", json.dumps(conf))
    app = os.path.join(d, "ai-inbox.exe")
    open(app, "wb").write(b"MZ\x00clean windows binary\x00/home/.cargo/registry/x.rs\x00")
    env = {**os.environ, "AI_INBOX_SECRETS_DIR": keys, "PYTHONDONTWRITEBYTECODE": "1"}
    for k in ("TAURI_SIGNING_PRIVATE_KEY", "TAURI_SIGNING_PRIVATE_KEY_PATH", "TAURI_SIGNING_PRIVATE_KEY_PASSWORD"):
        env.pop(k, None)

    def run(setup, app_exe=app, extra=(), env_over=None, fresh=True):
        out = os.path.join(d, "out")
        if fresh:
            shutil.rmtree(out, ignore_errors=True)
        args = ["bash", os.path.join(HERE, "sign-win.sh"), "--out", out, "--app-exe", app_exe, "--conf", conf_path, *extra, setup]
        p = subprocess.run(args, capture_output=True, text=True, env={**env, **(env_over or {})})
        return p.returncode, p.stdout + p.stderr, out

    def installer(name, data=b"MZ\x90\x00 fake nsis installer", sub=""):
        os.makedirs(os.path.join(d, sub), exist_ok=True)
        path = os.path.join(d, sub, name)
        open(path, "wb").write(data + secrets.token_bytes(32))
        return path

    setup = installer("Conoti AI_0.13.0_x64-setup.exe")
    code, text, out = run(setup)
    asset = os.path.join(out, "Conoti-AI_0.13.0_x64-setup.exe")
    check("서명: 통과", code == 0 and os.path.isfile(asset + ".sig"), text[-400:])
    check("서명: 사본 이름의 공백 → '-' · 내용 그대로", os.path.isfile(asset) and open(asset, "rb").read() == open(setup, "rb").read())
    check("서명: 값(암호·개인키)을 찍지 않는다", password not in text and key_text not in text and key_text[:40] not in text)
    check("서명: SHA-256 을 찍는다", hashlib.sha256(open(asset, "rb").read()).hexdigest() in text, text[-300:])
    if os.path.isfile(asset + ".sig"):
        trusted = base64.b64decode(open(asset + ".sig").read().strip()).decode().splitlines()[2]
        check("서명: 신뢰 주석에 판 · 첨부 이름", "\tversion:0.13.0" in trusted and "file:Conoti-AI_0.13.0_x64-setup.exe" in trusted, trusted)
        r = subprocess.run([sys.executable, os.path.join(HERE, "verify-sig.py"), asset, asset + ".sig", conf_path], capture_output=True, text=True)
        check("서명: verify-sig.py 통과", r.returncode == 0, r.stdout + r.stderr)
        # 같은 열쇠로 tauri 가 서명한 맥 묶음과 함께 latest.json — 파이썬 검증기가 tauri 의 실제 서명을 받는다
        mac = os.path.join(out, "Conoti-AI.app.tar.gz")
        fake_mac_bundle(mac, [ARM64, X86_64])
        r = subprocess.run([tauri, "signer", "sign", "--app-version", "0.13.0", mac], capture_output=True, text=True,
                           env={**env, "TAURI_SIGNING_PRIVATE_KEY_PATH": key, "TAURI_SIGNING_PRIVATE_KEY_PASSWORD": password})
        ml = load("make_latest", "make-latest.py")
        log = "## 0.13.0 (2026-10-09)\n\n- 새 판\n"
        try:
            doc = ml.build("v0.13.0", repo, conf, log, mac, asset)
            ok = doc["platforms"]["windows-x86_64"]["signature"] == open(asset + ".sig").read().strip()
        except SystemExit as e:
            ok, doc = False, str(e)
        check("latest.json: tauri 서명(맥·Windows)을 검증해 받는다", r.returncode == 0 and ok, str(doc)[-300:] + r.stderr[-200:])
        # 서명된 판(0.13.0) ≠ 태그 판(0.13.1) — 설정 판·파일 이름을 태그에 맞춰도 서명이 다르면 멈춘다
        conf2 = json.loads(json.dumps(conf))
        conf2["version"] = "0.13.1"
        renamed = os.path.join(out, "Conoti-AI_0.13.1_x64-setup.exe")
        shutil.copy(asset, renamed)
        shutil.copy(asset + ".sig", renamed + ".sig")
        try:
            ml.build("v0.13.1", repo, conf2, "## 0.13.1\n\n- x\n", mac, renamed)
            check("latest.json: tauri 서명의 판 ≠ 태그 판이면 멈춤", False)
        except SystemExit as e:
            check("latest.json: tauri 서명의 판 ≠ 태그 판이면 멈춤", "서명된 판 0.13.0" in str(e), str(e))

    def refused(why, setup_path, want=None, **kw):
        code, text, out = run(setup_path, **kw)
        left = [f for f in os.listdir(out) if f.endswith(".sig")] if os.path.isdir(out) else []
        check(f"서명: 멈춤 — {why}", code != 0 and not left and (want is None or want in text), text[-300:])
        check(f"서명: 멈춤에도 값을 찍지 않음 — {why}", password not in text and key_text[:40] not in text)

    refused("이름의 판 ≠ 설정 판", installer("Conoti AI_0.12.9_x64-setup.exe"), "판")
    refused("NSIS 설치 파일 이름이 아님", installer("Conoti AI_0.13.0_x64.msi"), "setup.exe")
    refused("MZ 가 아님", installer("Conoti AI_0.13.0_x64-setup.exe", b"PK\x03\x04", sub="notpe"), "MZ")
    nd = load("assert_no_dev", "assert-no-dev.py")
    dev_host = dict(nd.needles())["개발 서버 주소(DEV_HOST)"]
    dev_app = os.path.join(d, "dev.exe")
    open(dev_app, "wb").write(b"MZ\x00" + dev_host.encode() + b"\x00")
    refused("개발 서버 흔적", setup, "개발", app_exe=dev_app)
    home_app = os.path.join(d, "home.exe")
    open(home_app, "wb").write(b"MZ\x00" + (os.path.expanduser("~") + "/.cargo/registry/src/x.rs").encode() + b"\x00")
    refused("홈 경로가 남은 실행 파일", setup, "경로", app_exe=home_app)
    win_app = os.path.join(d, "winpath.exe")
    open(win_app, "wb").write(b"MZ\x00" + "C:\\Users\\builder\\src\\main.rs".encode("utf-16-le") + b"\x00")
    refused("--forbid 로 더한 경로(UTF-16)", setup, "경로", app_exe=win_app, extra=("--forbid", "C:\\Users\\builder"))
    refused("열쇠 폴더 없음", setup, "업데이터 서명 파일이 없습니다", env_over={"AI_INBOX_SECRETS_DIR": os.path.join(d, "nope")})
    os.chmod(os.path.join(keys, "updater.key"), 0o644)
    refused("열쇠 권한이 넓음", setup, "권한이 넓습니다")
    os.chmod(os.path.join(keys, "updater.key"), 0o600)
    write_text(keys, "updater.password", "wrong-" + password)
    os.chmod(os.path.join(keys, "updater.password"), 0o600)
    code, text, out = run(setup)
    check("서명: 멈춤 — 틀린 암호(사본·서명을 남기지 않음)", code != 0 and not os.path.exists(asset + ".sig") and not os.path.exists(asset), text[-300:])
    check("서명: 틀린 암호도 찍지 않음", ("wrong-" + password) not in text and password not in text)
    write_text(keys, "updater.password", password)
    os.chmod(os.path.join(keys, "updater.password"), 0o600)
    # 지난 실행이 남긴 사본·서명 — 이번 실행이 멈추면 둘 다 남지 않고(옛 쌍을 새것으로 착각해 올리지 않게), 통과하면 새 서명으로 바뀐다
    code, text, out = run(setup)
    check("서명: 다시 통과", code == 0, text[-300:])
    open(asset + ".sig", "w").write("stale")
    code, text, _ = run(setup, app_exe=dev_app, fresh=False)
    check("서명: 멈춘 실행은 지난 사본·서명을 남기지 않는다", code != 0 and not os.path.exists(asset) and not os.path.exists(asset + ".sig"), text[-300:])
    open(asset, "wb").write(b"old copy")
    open(asset + ".sig", "w").write("stale")
    code, text, _ = run(setup, fresh=False)
    check("서명: 다시 서명하면 옛 사본·서명을 새것으로", code == 0 and open(asset, "rb").read() == open(setup, "rb").read()
          and open(asset + ".sig").read() != "stale", text[-300:])


def test_embed_selftest_server():
    """embed-selftest.py — 가짜 서버가 시험 페이지 네 개만 주고(그 밖 404), 페이지의 시나리오가 앱 판정(embed/selftest.rs)이 기다리는 것과 같다"""
    import urllib.request, urllib.error
    es = load("embed_selftest", "embed-selftest.py")
    srv, served = es.make_server()
    port = srv.server_address[1]
    try:
        def get(path):
            try:
                with urllib.request.urlopen(f"http://127.0.0.1:{port}{path}", timeout=5) as r:
                    return r.status, r.read().decode("utf-8"), r.headers.get("Content-Type", "")
            except urllib.error.HTTPError as e:
                return e.code, "", ""
        for path in ("/app/?embed=desktop", "/app/frame.html?n=same", "/app/next.html", "/app/embed-ended?r=logout"):
            st, body, ctype = get(path)
            check(f"시험 페이지 {path}", st == 200 and "text/html" in ctype and len(body) > 20, str(st))
        st, body, _ = get("/app/?embed=desktop")
        check("교차 출처 프레임 주소를 채운다", f"http://localhost:{port}/app/frame.html" in body and "__CROSS__" not in body)
        check("그 밖은 404(/outside)", get("/outside")[0] == 404)
    finally:
        srv.shutdown()
    with open(os.path.join(HERE, "..", "src-tauri", "src", "embed", "selftest.rs"), encoding="utf-8") as f:
        rs = f.read()
    for needle in ("https://example.com/selftest", "mailto:", "tel:", "https://example.com/cb", "http://example.com/", "/outside",
                   "https://example.org/", "/app/next.html", "selftest:", "selftest_ping", "https://example.com/burst", "app_frames",
                   "tauri://localhost"):
        check(f"앱 판정과 페이지가 같은 것을 본다: {needle}", needle in rs and (needle in es.INDEX or needle in es.NEXT), needle)
    check("끝 화면 이유 logout", "embed-ended?r=logout" in es.NEXT and '"logout"' in rs)


def main():
    with tempfile.TemporaryDirectory(prefix="relscripts-") as tmp:
        test_verify_sig(tmp)
        test_bridge_check(tmp)
        test_assert_no_dev(tmp)
        test_assert_no_paths(tmp)
        notices = test_gen_third_party(tmp)
        test_release_notes(tmp, notices)
        test_make_latest(tmp)
        test_sign_win(tmp)
        test_embed_selftest_server()
    if FAILS:
        sys.exit(f"실패 {len(FAILS)}건: {', '.join(FAILS)}")
    print("모두 통과")


if __name__ == "__main__":
    main()
