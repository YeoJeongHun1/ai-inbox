#!/usr/bin/env python3
"""오픈소스 고지(THIRD-PARTY-NOTICES.md)를 만든다 — 외부 패키지 없음(표준 라이브러리만).

출하 의존성만 모은다:
- Rust 크레이트 = 공개 릴리스 구성(cargo 기능 없음)의 macOS(aarch64·x86_64)·Windows(x86_64) 대상 크레이트 트리
  (`cargo tree --locked --target <대상> -e normal` 의 합집합, 이 앱 자신 제외). 크레이트 정보는 `cargo metadata --locked`.
- npm 패키지 = package-lock.json 에서 개발용(`dev`)이 아닌 패키지(화면 묶음에 들어갈 수 있는 런타임 의존).
- 레포에 복사해 둔 외부 코드 = 아래 `VENDORED` 표(IDE 확장의 `ide/vscode/vendor/` — 앱 실행 파일에 묶여 설치 때 vsix 로 나간다).
  그 폴더에 표에 없는 코드 파일이 있거나 표의 파일이 없으면 멈춘다.
이름·버전·라이선스 식별자·저작권 고지·라이선스 본문을 적는다. 본문은 패키지 폴더(cargo 레지스트리 소스 · node_modules)의
LICENSE·LICENCE·COPYING·NOTICE·COPYRIGHT·UNLICENSE 파일 그대로이고, 같은 본문은 한 번만 싣는다.
라이선스 파일이 없는 패키지는 SPDX 표준 본문(scripts/spdx/<식별자>.txt — SPDX license-list-data 의 text/ 그대로)으로 채우고
목록에 표시한다. 새 식별자가 필요하면 그 파일을 더한다.

멈추는 경우(종료 1): GPL·LGPL·AGPL 계열을 피할 수 없는 패키지 · 라이선스를 알 수 없는 패키지 · 채울 본문이 없는 패키지 ·
소스 폴더가 없는 패키지(먼저 `cargo fetch --locked` · `npm ci`) · 표에 없는 복사본 · 산출물에 이 컴퓨터의 홈 경로가 들어간 경우.

사용: python3 scripts/gen-third-party.py --out <파일> [--offline]
      (공개 릴리스에 자산 THIRD-PARTY-NOTICES.md 로 첨부한다 — 레포에 커밋하지 않는 생성물. 절차는 release.yml 머리말)
시험: scripts/test-release-scripts.py
"""
import argparse, hashlib, json, os, re, subprocess, sys

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
SPDX_DIR = os.path.join(HERE, "spdx")
# 공개 릴리스가 묶는 대상(build-app.sh --universal = aarch64 + x86_64 · build-win-xwin.sh = Windows x64)
TARGETS = ("aarch64-apple-darwin", "x86_64-apple-darwin", "x86_64-pc-windows-msvc")
# MPL-2.0 구성 요소의 원본 소스 위치 절 — release-notes.py 가 같은 머리로 찾는다
MPL_HEAD = "## MPL-2.0 구성 요소 / MPL-2.0 components"

LICENSE_FILE = re.compile(r"^(?:licen[cs]e|copying|notice|copyright|unlicense)s?(?:[-_.][A-Za-z0-9._-]*)?$", re.I)
CODE_EXT = re.compile(r"\.(?:rs|py|js|mjs|cjs|ts|tsx|d\.ts|json|toml|c|h|cc|go|sh|html|css|map)$", re.I)
MAX_FILE = 512 * 1024
COPYLEFT = re.compile(r"^(?:A|L)?GPL(?:-|\+|$)", re.I)
TREE_LINE = re.compile(r"^(\S+) v(\S+)(?: \(([^)]*)\))?(?: \(\*\))?$")

# 레포에 그대로 복사해 둔 외부 코드 — 앱 실행 파일에 묶여 나간다(IDE 확장 vsix · `src-tauri/src/session_ide.rs` 의 EXT_FILES).
# 판을 올리면 이 표와 docs/IDE-BRIDGE.md 의 vendor 판 문장을 같이 고친다. 경로는 레포 기준 `/` 구분.
VENDOR_DIRS = ("ide/vscode/vendor",)
VENDORED = (
    {"name": "@xterm/headless", "version": "6.0.0", "license": "MIT", "repository": "https://github.com/xtermjs/xterm.js",
     "files": ("ide/vscode/vendor/xterm-headless.js",), "license_files": ("ide/vscode/vendor/LICENSE-xterm.txt",)},
    {"name": "@xterm/addon-unicode11", "version": "0.9.0", "license": "MIT", "repository": "https://github.com/xtermjs/xterm.js",
     "files": ("ide/vscode/vendor/addon-unicode11.js",), "license_files": ("ide/vscode/vendor/LICENSE-xterm.txt",)},
)


def out(*a):
    print(*a, file=sys.stderr)


# ── SPDX 식별식 ─────────────────────────────────────────────────────────────

def parse_spdx(expr):
    """SPDX 식별식(AND·OR·WITH·괄호, 옛 꼴 `A/B` = OR)을 나무로. 못 읽으면 ValueError"""
    if not expr or not expr.strip():
        raise ValueError("빈 식")
    toks = re.findall(r"\(|\)|[^\s()]+", expr.replace("/", " OR "))
    pos = 0

    def peek():
        return toks[pos].upper() if pos < len(toks) else None

    def take():
        nonlocal pos
        pos += 1
        return toks[pos - 1]

    def factor():
        if peek() == "(":
            take()
            node = disj()
            if peek() != ")":
                raise ValueError(f"괄호가 닫히지 않음: {expr}")
            take()
            return node
        if peek() in (None, ")", "AND", "OR", "WITH"):
            raise ValueError(f"식별자가 와야 함: {expr}")
        name = take()
        if peek() == "WITH":
            take()
            if peek() in (None, "(", ")", "AND", "OR"):
                raise ValueError(f"WITH 뒤 예외 이름: {expr}")
            return ("id", name, take())
        return ("id", name, None)

    def conj():
        parts = [factor()]
        while peek() == "AND":
            take()
            parts.append(factor())
        return parts[0] if len(parts) == 1 else ("and", parts)

    def disj():
        parts = [conj()]
        while peek() == "OR":
            take()
            parts.append(conj())
        return parts[0] if len(parts) == 1 else ("or", parts)

    tree = disj()
    if pos != len(toks):
        raise ValueError(f"남은 글자: {expr}")
    return tree


def license_ids(tree):
    if tree[0] == "id":
        return [tree[1]]
    return [i for p in tree[1] for i in license_ids(p)]


def choose(tree):
    """GPL 계열 없이 지킬 수 있는 라이선스 묶음(앞쪽 선택지 우선). 피할 수 없으면 None"""
    if tree[0] == "id":
        return None if COPYLEFT.match(tree[1]) else [tree[1]]
    if tree[0] == "or":
        for p in tree[1]:
            c = choose(p)
            if c is not None:
                return c
        return None
    got = []
    for p in tree[1]:
        c = choose(p)
        if c is None:
            return None
        got += c
    return got


def norm_expr(expr):
    return re.sub(r"\s+", " ", expr.replace("/", " OR ")).strip()


# ── 패키지 모으기 ───────────────────────────────────────────────────────────

def run_cargo(args, cwd):
    # CI 가 CARGO_TERM_COLOR=always 를 줘도 출력에 색 코드가 섞이지 않게 한다(`cargo tree` 줄을 읽는 쪽이 깨진다)
    env = {**os.environ, "CARGO_TERM_COLOR": "never", "NO_COLOR": "1"}
    r = subprocess.run(["cargo", "--color", "never", *args], cwd=cwd, capture_output=True, text=True, encoding="utf-8", env=env)
    if r.returncode != 0:
        raise SystemExit(f"cargo {' '.join(args[:2])} 실패:\n{r.stderr[-2000:]}")
    return r.stdout


def parse_tree(text):
    """`cargo tree --prefix none --format {p}` 출력 → {(이름, 버전): 경로 꼴 출처(로컬 패키지) 또는 None}"""
    found = {}
    for line in text.splitlines():
        line = line.strip()
        if not line:
            continue
        m = TREE_LINE.match(line)
        if not m:
            raise SystemExit(f"cargo tree 줄을 읽지 못함: {line!r}")
        name, ver, src = m.group(1), m.group(2), m.group(3)
        local = src if src and (src.startswith("/") or re.match(r"^[A-Za-z]:\\", src)) else None
        found[(name, ver)] = local
    return found


def crate_packages(tree_texts, metadata):
    """여러 대상의 트리 합집합에서 로컬 패키지(이 앱)를 빼고 metadata 의 크레이트 정보와 잇는다"""
    union = {}
    per_target = {}
    for target, text in tree_texts.items():
        t = parse_tree(text)
        per_target[target] = sum(1 for v in t.values() if v is None)
        union.update(t)
    by_key = {}
    for p in metadata["packages"]:
        by_key.setdefault((p["name"], p["version"]), p)
    pkgs = []
    for (name, ver), local in sorted(union.items()):
        if local is not None:
            continue  # 이 앱 자신(경로 패키지)
        meta = by_key.get((name, ver))
        if meta is None:
            raise SystemExit(f"cargo metadata 에 없는 크레이트: {name} {ver}")
        if not (meta.get("source") or "").startswith("registry+"):
            raise SystemExit(f"레지스트리 밖의 크레이트(출처 확인 필요): {name} {ver} {meta.get('source')}")
        pkgs.append({
            "kind": "crate",
            "name": name,
            "version": ver,
            "license": meta.get("license"),
            "license_file": meta.get("license_file"),
            "dir": os.path.dirname(meta["manifest_path"]),
            "authors": [a for a in (meta.get("authors") or []) if a],
            "repository": meta.get("repository") or meta.get("homepage"),
            "origin": f"https://crates.io/crates/{name}/{ver}",
        })
    return pkgs, per_target


def npm_packages(root):
    lock = json.load(open(os.path.join(root, "package-lock.json"), encoding="utf-8"))
    if lock.get("lockfileVersion", 0) < 2 or "packages" not in lock:
        raise SystemExit("package-lock.json 은 lockfileVersion 2 이상이어야 한다(packages 표)")
    pkgs = []
    for key, v in sorted(lock["packages"].items()):
        if not key or v.get("dev") or v.get("link"):
            continue
        name = v.get("name") or key.rsplit("node_modules/", 1)[-1]
        d = os.path.join(root, *key.split("/"))
        author, repo = [], None
        pj = os.path.join(d, "package.json")
        if os.path.isfile(pj):
            info = json.load(open(pj, encoding="utf-8"))
            a = info.get("author")
            if isinstance(a, dict):
                a = a.get("name")
            if a:
                author = [a]
            r = info.get("repository")
            repo = r.get("url") if isinstance(r, dict) else r
            if isinstance(repo, str):
                repo = re.sub(r"^git\+", "", repo)
                repo = re.sub(r"\.git$", "", repo)
                repo = re.sub(r"^git://", "https://", repo)
                if re.match(r"^[\w.-]+/[\w.-]+$", repo):
                    repo = "https://github.com/" + repo
        elif not v.get("optional"):
            raise SystemExit(f"node_modules 에 없는 패키지: {key} — 먼저 npm ci")
        lic = v.get("license")
        if isinstance(lic, dict):
            lic = lic.get("type")
        pkgs.append({
            "kind": "npm",
            "name": name,
            "version": v.get("version", "?"),
            "license": lic,
            "license_file": None,
            "dir": d if os.path.isdir(d) else None,
            "authors": author,
            "repository": repo if isinstance(repo, str) and repo.startswith("http") else None,
            "origin": f"https://www.npmjs.com/package/{name}/v/{v.get('version', '')}",
        })
    # 같은 이름·버전이 여러 폴더에 깔려 있으면 한 번만
    seen, uniq = set(), []
    for p in pkgs:
        k = (p["name"], p["version"])
        if k not in seen:
            seen.add(k)
            uniq.append(p)
    return uniq


def vendored_packages(root, table=VENDORED, dirs=VENDOR_DIRS):
    """레포에 복사해 둔 외부 코드 → (패키지 항목, 문제 목록). 표의 파일이 없거나 폴더에 표에 없는 코드 파일이 있으면 문제"""
    pkgs, problems, listed = [], [], set()
    for v in table:
        missing = [r for r in (*v["files"], *v["license_files"]) if not os.path.isfile(os.path.join(root, *r.split("/")))]
        if missing:
            problems.append(f"{v['name']} {v['version']}: 복사해 둔 파일이 없다({', '.join(missing)})")
            continue
        listed.update(v["files"])
        pkgs.append({
            "kind": "vendored",
            "name": v["name"],
            "version": v["version"],
            "license": v["license"],
            "license_file": None,
            "dir": None,
            "paths": [os.path.join(root, *r.split("/")) for r in v["license_files"]],
            "authors": [],
            "repository": v.get("repository"),
            "origin": f"https://www.npmjs.com/package/{v['name']}/v/{v['version']}",
        })
    for d in dirs:
        full = os.path.join(root, *d.split("/"))
        if not os.path.isdir(full):
            continue
        for n in sorted(os.listdir(full)):
            rel = f"{d}/{n}"
            if os.path.isfile(os.path.join(full, n)) and not (LICENSE_FILE.match(n) and not CODE_EXT.search(n)) and rel not in listed:
                problems.append(f"{rel}: 고지 표(VENDORED)에 없는 복사본 — 이름·판·라이선스를 표에 더한다")
    return pkgs, problems


def read_text(path):
    return open(path, "rb").read().decode("utf-8", "replace").replace("\r\n", "\n").strip("\n")


def license_files(pkg):
    """패키지 폴더 맨 위(+ LICENSES/)의 라이선스·고지 파일 → [(상대 이름, 글)]. 복사본은 표가 정한 파일만"""
    if pkg.get("paths"):
        return [(os.path.basename(p), t) for p in pkg["paths"] for t in [read_text(p)] if t.strip()]
    d = pkg["dir"]
    if not d or not os.path.isdir(d):
        return []
    names = set()
    for n in os.listdir(d):
        if LICENSE_FILE.match(n) and not CODE_EXT.search(n) and os.path.isfile(os.path.join(d, n)):
            names.add(n)
    sub = os.path.join(d, "LICENSES")
    if os.path.isdir(sub):
        for n in os.listdir(sub):
            if os.path.isfile(os.path.join(sub, n)) and not CODE_EXT.search(n):
                names.add("LICENSES/" + n)
    lf = pkg.get("license_file")
    if lf:
        p = os.path.normpath(os.path.join(d, lf))
        if os.path.isfile(p) and os.path.dirname(os.path.relpath(p, d)) in ("", "LICENSES"):
            names.add(os.path.relpath(p, d).replace(os.sep, "/"))
    found = []
    for n in sorted(names, key=str.lower):
        p = os.path.join(d, *n.split("/"))
        if os.path.getsize(p) > MAX_FILE:
            raise SystemExit(f"{pkg['name']} {pkg['version']}: 라이선스 파일이 너무 크다({n})")
        text = read_text(p)
        if text.strip():
            found.append((n, text))
    return found


# 저작권 표시 줄 — "Copyright …" · "© …" · "(c) 2020 …"(조항 번호 "(c) You must …" 는 아님)
COPYRIGHT_LINE = re.compile(r"^\s*(?:[#*/;-]+\s*)?(?:copyright\b|\(c\)\s*\d|©)", re.I)
PLACEHOLDER = re.compile(r"\[yyyy\]|\{yyyy\}|<year>|\[name of copyright owner\]|<copyright holders?>|\{name of copyright owner\}", re.I)


def copyright_lines(texts):
    seen, lines = set(), []
    for t in texts:
        for line in t.splitlines():
            s = line.strip()
            if not COPYRIGHT_LINE.match(s) or PLACEHOLDER.search(s) or len(s) > 300:
                continue
            # Apache·MPL 본문의 정의·조항 문장(저작권자 표시가 아님)은 빼고 연도나 이름이 있는 줄만
            if re.search(r"copyright (?:notice|license|owner|statement)s?\b|copyright and (?:license|permission)|copyright holders? (?:and|or|be)", s, re.I):
                continue
            if s.upper() == s and not re.search(r"\d", s):
                continue  # 대문자 제목 줄
            if not re.search(r"\d{4}|[A-Za-z]{3,}\s+[A-Za-z]", s[9:] if s.lower().startswith("copyright") else s):
                continue
            key = s.lower()
            if key not in seen:
                seen.add(key)
                lines.append(s)
    return lines


def spdx_text(ident):
    p = os.path.join(SPDX_DIR, f"{ident}.txt")
    if os.path.isfile(p):
        return open(p, encoding="utf-8").read().strip("\n")
    return None


# ── 정리·글 짓기 ─────────────────────────────────────────────────────────────

def analyse(pkgs):
    """각 패키지에 본문·저작권·선택 라이선스를 붙인다. 문제 목록을 함께 돌려준다"""
    problems = []
    for p in pkgs:
        expr = p.get("license")
        p["files"] = license_files(p)
        if p["kind"] == "crate" and not os.path.isdir(p["dir"] or ""):
            problems.append(f"{p['name']} {p['version']}: 소스 폴더가 없다 — 먼저 `cargo fetch --locked`")
            continue
        if not expr:
            if p["files"]:
                p["expr"], p["chosen"], p["ids"] = "(파일 참조)", [], []
                p["filled"] = False
                problems.append(f"{p['name']} {p['version']}: 라이선스 식별자가 없다(파일만 있음 — 확인 필요)")
                continue
            problems.append(f"{p['name']} {p['version']}: 라이선스를 알 수 없다")
            continue
        try:
            tree = parse_spdx(expr)
        except ValueError as e:
            problems.append(f"{p['name']} {p['version']}: 라이선스 식 해석 실패 — {e}")
            continue
        p["expr"] = norm_expr(expr)
        p["ids"] = license_ids(tree)
        p["chosen"] = choose(tree)
        if p["chosen"] is None:
            problems.append(f"{p['name']} {p['version']}: GPL 계열을 피할 수 없다({p['expr']})")
            continue
        p["filled"] = not p["files"]
        if p["filled"]:
            texts = []
            for ident in dict.fromkeys(p["chosen"]):
                t = spdx_text(ident)
                if t is None:
                    problems.append(f"{p['name']} {p['version']}: 라이선스 파일이 없고 SPDX 표준 본문도 없다({ident} — scripts/spdx/{ident}.txt)")
                    break
                texts.append((f"SPDX {ident}", t))
            p["files"] = texts
        p["copyright"] = copyright_lines([t for n, t in p["files"] if not n.startswith("SPDX ")])
    return problems


def summary(pkgs):
    crates = [p for p in pkgs if p["kind"] == "crate"]
    npms = [p for p in pkgs if p["kind"] == "npm"]
    vendored = [p for p in pkgs if p["kind"] == "vendored"]

    def dist(group):
        d = {}
        for p in group:
            d[p.get("expr") or "?"] = d.get(p.get("expr") or "?", 0) + 1
        return dict(sorted(d.items(), key=lambda kv: (-kv[1], kv[0])))

    def by_id(group):
        d = {}
        for p in group:
            for i in dict.fromkeys(p.get("ids") or []):
                d[i] = d.get(i, 0) + 1
        return dict(sorted(d.items(), key=lambda kv: (-kv[1], kv[0])))

    def required(group, ident):
        return sorted(f"{p['name']} {p['version']}" for p in group if ident in (p.get("chosen") or []))

    gpl_any = sorted(f"{p['name']} {p['version']}" for p in pkgs if any(COPYLEFT.match(i) for i in p.get("ids") or []))
    return {
        "crates": len(crates),
        "npm": len(npms),
        "vendored": len(vendored),
        "filled": sorted(f"{p['kind']}:{p['name']} {p['version']}" for p in pkgs if p.get("filled")),
        "gpl_required": sorted(f"{p['name']} {p['version']}" for p in pkgs if p.get("chosen") is None and p.get("ids")),
        "gpl_optional": gpl_any,
        "mpl_required": required(pkgs, "MPL-2.0"),
        "crate_expr": dist(crates),
        "npm_expr": dist(npms),
        "ids": by_id(pkgs),
    }


def fence_for(text):
    longest = max((len(m) for m in re.findall(r"`+", text)), default=0)
    return "`" * max(3, longest + 1)


def md_cell(s):
    return (s or "").replace("|", "\\|").replace("\n", " ")


def render(pkgs, version, per_target, stats):
    texts = {}  # 본문 지문 → (번호, 이름, 글)
    for p in pkgs:
        refs = []
        for n, t in p["files"]:
            h = hashlib.sha256(t.encode()).hexdigest()
            if h not in texts:
                texts[h] = (len(texts) + 1, n, t)
            refs.append((n, texts[h][0]))
        p["refs"] = refs

    L = []
    L.append("# 오픈소스 고지 / Third-party notices")
    L.append("")
    L.append(f"Conoti AI {version} 공개 릴리스(macOS · Windows)에 들어가는 외부 구성 요소와 그 라이선스입니다. "
             "`scripts/gen-third-party.py` 가 릴리스 때 만든 파일입니다.")
    L.append("")
    L.append(f"- Rust 크레이트 {stats['crates']}개 — 릴리스 구성(빌드 기능 없음)의 "
             + " · ".join(f"`{t}` {n}개" for t, n in per_target.items()) + "의 합집합")
    L.append(f"- npm 패키지 {stats['npm']}개 — 화면의 런타임 의존(개발용 제외)")
    if stats.get("vendored"):
        L.append(f"- 레포에 복사해 넣은 외부 코드 {stats['vendored']}개(종류 `vendored`) — IDE 확장(앱이 설치할 때 묶는 vsix)에 그대로 들어가는 파일")
    L.append("- 라이선스 본문은 각 패키지에 든 파일 그대로입니다(같은 본문은 한 번만). "
             "패키지에 라이선스 파일이 없으면 **SPDX 표준 본문**으로 채우고 목록에 `표준 본문` 으로 표시합니다.")
    L.append("- 여러 라이선스 중 고를 수 있는 구성 요소(`A OR B`)는 그 선택지 그대로 적습니다.")
    if stats["mpl_required"]:
        L.append("- MPL-2.0 구성 요소는 **수정 없이** 사용합니다. 그 소스 코드는 각 항목의 `원본` 주소(crates.io · 저장소)에서 받을 수 있습니다.")
    L.append("")
    L.append("This file lists the third-party components shipped in the Conoti AI release builds and their licenses. "
             "License texts are copied from each package; packages without a license file use the SPDX standard text (marked). "
             "MPL-2.0 components are used unmodified; their source code is available at the listed origin.")
    L.append("")
    L.append("## 목록 / Components")
    L.append("")
    L.append("| 종류 | 이름 | 버전 | 라이선스 | 본문 | 원본 |")
    L.append("|---|---|---|---|---|---|")
    for p in pkgs:
        body = ", ".join(f"[T{num}](#t{num})" for _, num in p["refs"])
        if p.get("filled"):
            body += " (표준 본문)"
        origin = f"[{'crates.io' if p['kind'] == 'crate' else 'npm'}]({p['origin']})"
        if p.get("repository"):
            origin += f" · [저장소]({p['repository']})"
        L.append(f"| {p['kind']} | {md_cell(p['name'])} | {md_cell(p['version'])} | {md_cell(p['expr'])} | {body} | {origin} |")
    L.append("")
    # MPL-2.0 을 고를 수밖에 없는 구성 요소 — 원본 소스 위치를 따로 모은다(release-notes.py 가 이 절을 읽어 릴리스 본문에 싣는다:
    # 머리 MPL_HEAD 와 줄 꼴 "- `이름` 판 — <원본>" 을 바꾸면 그쪽도 같이)
    mpl = [p for p in pkgs if "MPL-2.0" in (p.get("chosen") or [])]
    if mpl:
        L.append(MPL_HEAD)
        L.append("")
        L.append("다음 구성 요소는 Mozilla Public License 2.0 으로 배포되며 Conoti AI 는 이를 **수정 없이** 사용합니다. "
                 "소스 코드는 각 항목의 원본 주소에서 받을 수 있고, MPL-2.0 본문은 아래 \"라이선스 본문\"에 있습니다(https://www.mozilla.org/MPL/2.0/).")
        L.append("")
        L.append("The following components are distributed under the Mozilla Public License 2.0 and are used by Conoti AI without modification. "
                 "Their source code is available at the origin listed for each; the MPL-2.0 text is included under \"License texts\" below.")
        L.append("")
        for p in mpl:
            L.append(f"- `{p['name']}` {p['version']} — <{p['origin']}>")
        L.append("")
    L.append("## 저작권 고지 / Copyright notices")
    L.append("")
    for p in pkgs:
        lines = p.get("copyright") or []
        if not lines and p.get("authors"):
            lines = ["저작자(패키지 정보): " + ", ".join(re.sub(r"\s*<[^>]*>", "", a) for a in p["authors"])]
        if not lines:
            lines = ["(패키지에 라이선스 파일·저작자 정보 없음 — 원본 저장소 참조)" if p.get("filled") else "(패키지에 별도 저작권 줄 없음 — 본문 참조)"]
        L.append(f"- **{md_cell(p['name'])} {md_cell(p['version'])}** — " + " / ".join(md_cell(s) for s in lines))
    L.append("")
    L.append("## 라이선스 본문 / License texts")
    for num, name, text in sorted(texts.values()):
        users = [f"{p['name']} {p['version']}" for p in pkgs if any(n == num for _, n in p["refs"])]
        L.append("")
        L.append(f'<a id="t{num}"></a>')
        L.append("")
        L.append(f"### T{num} — {name}")
        L.append("")
        shown = ", ".join(users[:12]) + (f" 외 {len(users) - 12}개" if len(users) > 12 else "")
        L.append(f"쓰는 곳: {shown}")
        L.append("")
        f = fence_for(text)
        L.append(f + "text")
        L.append(text)
        L.append(f)
    L.append("")
    return "\n".join(L)


def generate(tree_texts, metadata, npm_root, version, home=None):
    """모으기 → 점검 → 글. (글, 요약, 문제 목록). npm_root = 레포 맨 위(package-lock.json · 복사본 폴더)"""
    crates, per_target = crate_packages(tree_texts, metadata)
    vendored, problems = vendored_packages(npm_root)
    pkgs = crates + npm_packages(npm_root) + vendored
    problems += analyse(pkgs)
    stats = summary(pkgs)
    if problems:
        return None, stats, problems
    doc = render(pkgs, version, per_target, stats)
    home = home if home is not None else os.path.expanduser("~")
    for needle in filter(None, {home, os.path.realpath(home), npm_root, os.path.realpath(npm_root)}):
        if len(needle) > 1 and needle in doc:
            problems.append("산출물에 이 컴퓨터의 경로가 들어갔다")
    return doc, stats, problems


def main():
    ap = argparse.ArgumentParser(description="출하 의존성의 오픈소스 고지(THIRD-PARTY-NOTICES.md)를 만든다")
    ap.add_argument("--out", required=True, help="쓸 파일(예: THIRD-PARTY-NOTICES.md — 레포에 커밋하지 않는다)")
    ap.add_argument("--offline", action="store_true", help="cargo 에 --offline 을 넘긴다(받아 둔 소스만)")
    a = ap.parse_args()
    manifest = os.path.join(ROOT, "src-tauri")
    extra = ["--offline"] if a.offline else []
    trees = {}
    for t in TARGETS:
        trees[t] = run_cargo(["tree", "--locked", *extra, "--target", t, "-e", "normal", "--prefix", "none", "--format", "{p}"], manifest)
    metadata = json.loads(run_cargo(["metadata", "--locked", *extra, "--format-version", "1"], manifest))
    version = json.load(open(os.path.join(manifest, "tauri.conf.json"), encoding="utf-8"))["version"]
    doc, stats, problems = generate(trees, metadata, ROOT, version)
    print(json.dumps(stats, ensure_ascii=False, indent=2))
    if problems:
        for p in problems:
            out("  문제: " + p)
        sys.exit(f"오픈소스 고지를 만들지 못함 — 문제 {len(problems)}건")
    with open(a.out, "w", encoding="utf-8", newline="\n") as f:
        f.write(doc)
    out(f"썼다: {a.out} ({len(doc.encode())} 바이트 · 크레이트 {stats['crates']} · npm {stats['npm']} · 복사본 {stats['vendored']} · 표준 본문 {len(stats['filled'])})")


if __name__ == "__main__":
    main()
