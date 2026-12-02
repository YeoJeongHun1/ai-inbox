#!/usr/bin/env python3
"""릴리스 본문(초안 릴리스의 설명)을 만든다 — 외부 패키지 없음.

릴리스 전용 저장소에는 소스·README 가 없으므로, 받는 사람이 볼 것은 본문에 모두 싣는다:
바뀐 점(CHANGELOG 의 그 판 절) · 설치 파일 · macOS Gatekeeper / Windows SmartScreen 첫 실행 안내 ·
받은 파일 확인(SHA256SUMS · 업데이터 서명 .sig 와 공개키) · 이용 조건(릴리스 저장소 루트의 TERMS.md 링크) ·
오픈소스 고지(첨부 THIRD-PARTY-NOTICES.md 안내 + 그 파일의 MPL-2.0 절에서 읽은 구성 요소와 원본 소스 위치).
GitHub 빌드 출처 증명(attestation)은 만들지 않는다 — 본문도 그것을 안내하지 않는다.

사용: python3 scripts/release-notes.py --tag v0.12.0 --repo <소유자/저장소> --notices THIRD-PARTY-NOTICES.md \
          --changelog CHANGELOG.md --conf src-tauri/tauri.conf.json --out notes.md
      (--repo 는 릴리스를 올리는 저장소 — 앱의 업데이트 주소와 같은 저장소여야 한다)
시험: scripts/test-release-scripts.py
"""
import argparse, base64, json, re, sys

# gen-third-party.py 가 짓는 MPL-2.0 절(머리 · 줄 꼴 "- `이름` 판 — <원본>") — 그쪽을 바꾸면 같이
NOTICES_TITLE = "# 오픈소스 고지 / Third-party notices"
MPL_HEAD = "## MPL-2.0 구성 요소 / MPL-2.0 components"
MPL_ITEM = re.compile(r"^- `([^`]+)` (\S+) — <(https://[^>\s]+)>$")
REPO = re.compile(r"^[A-Za-z0-9-]+/[A-Za-z0-9._-]+$")


def changelog_section(text, version):
    """`## 0.12.0` 또는 `## 0.12.0 (날짜)` 절 — 앱의 update::notes_for · make-latest.py(latest.json) 와 같은 규칙"""
    notes, on = [], False
    for line in text.splitlines():
        if line.startswith("## "):
            head = line[3:].strip()
            on = head == version or head.startswith(version + " ")
            continue
        if on:
            notes.append(line.rstrip())
    return "\n".join(notes).strip()


def changelog_heads(text, version):
    """그 판에 맞는 절 머리들 — 하나여야 하고 "(준비 중)" 이 남아 있으면 안 된다(공개 전에 지운다)"""
    return [line[3:].strip() for line in text.splitlines()
            if line.startswith("## ") and (line[3:].strip() == version or line[3:].strip().startswith(version + " "))]


def updater_pubkey(conf):
    """tauri.conf.json 의 업데이터 공개키(minisign 공개키 파일을 base64 로 싼 것) → minisign `-P` 에 넣는 한 줄"""
    raw = base64.b64decode(conf["plugins"]["updater"]["pubkey"]).decode()
    lines = [l.strip() for l in raw.splitlines() if l.strip()]
    if len(lines) != 2 or not lines[0].startswith("untrusted comment:") or not lines[1].startswith("RW"):
        raise SystemExit("업데이터 공개키 꼴이 아니다(minisign 공개키 두 줄)")
    return lines[1]


def terms_url(conf, repo):
    """이용 조건 링크 — 릴리스를 올리는 저장소 루트의 TERMS.md. 그 저장소가 앱의 업데이트 주소와 다르면 멈춘다
    (앱이 받는 곳 · 릴리스 · 조건 문서가 한 저장소에 있어야 한다)"""
    if not REPO.match(repo or ""):
        raise SystemExit(f"저장소 이름 꼴(소유자/저장소)이 아니다: {repo!r}")
    endpoints = conf.get("plugins", {}).get("updater", {}).get("endpoints") or []
    want = f"https://github.com/{repo}/releases/"
    if not endpoints or not all(e.startswith(want) for e in endpoints):
        raise SystemExit(f"업데이트 주소 {endpoints} 가 릴리스 저장소 {repo} 가 아니다")
    return f"https://github.com/{repo}/blob/main/TERMS.md"


def mpl_components(notices):
    """첨부하는 오픈소스 고지(gen-third-party.py 가 지은 THIRD-PARTY-NOTICES.md)의 MPL-2.0 절 → [(이름, 판, 원본 주소)].
    절이 없으면(MPL-2.0 구성 요소 없음) 빈 목록. 다른 파일이거나 절의 줄을 못 읽으면 멈춘다"""
    lines = notices.splitlines()
    if not lines or lines[0] != NOTICES_TITLE:
        raise SystemExit("오픈소스 고지 파일이 아니다(gen-third-party.py 가 지은 THIRD-PARTY-NOTICES.md 를 넘긴다)")
    found, on = [], False
    for line in lines:
        if line.startswith("## "):
            on = line == MPL_HEAD
            continue
        if on and line.startswith("- "):
            m = MPL_ITEM.match(line)
            if not m:
                raise SystemExit(f"MPL-2.0 절의 줄을 읽지 못함: {line!r}")
            found.append(m.groups())
    return found


def build(tag, changelog_text, conf, repo, notices):
    version = tag[1:] if tag.startswith("v") else tag
    if conf.get("version") != version:
        raise SystemExit(f"태그 판 {version} 과 tauri.conf.json 판 {conf.get('version')} 이 다르다")
    changes = changelog_section(changelog_text, version)
    if not changes:
        raise SystemExit(f"CHANGELOG.md 에 {version} 절이 없다")
    heads = changelog_heads(changelog_text, version)
    if len(heads) != 1:
        raise SystemExit(f"CHANGELOG.md 에 {version} 절이 하나가 아니다: {heads}")
    if "준비 중" in heads[0]:
        raise SystemExit(f"CHANGELOG.md 절 머리에 '(준비 중)' 이 남아 있다: ## {heads[0]}")
    product = conf.get("productName", "Conoti AI")
    file_base = product.replace(" ", "-")
    key = updater_pubkey(conf)
    terms = terms_url(conf, repo)
    mpl = mpl_components(notices)
    L = []
    L += [f"## {product} {version}", "", "### 바뀐 점", "", changes, ""]
    L += [
        "### 설치",
        "",
        "| OS | 파일 |",
        "|---|---|",
        f"| macOS (Apple Silicon · Intel) | `{file_base}_{version}_universal.dmg` |",
        f"| Windows 10/11 (x64) | `{file_base}_{version}_x64-setup.exe` |",
        "",
        "Apple·Microsoft 개발자 서명과 macOS 공증(notarization)이 없는 앱입니다(macOS 는 ad-hoc 서명). 그래서 처음 열 때 운영체제가 한 번 막을 수 있습니다.",
        "",
        "**macOS 처음 실행 (Gatekeeper)**",
        "",
        f"1. DMG 를 열고 `{product}` 를 `응용 프로그램`(Applications) 폴더로 끌어 옮깁니다.",
        f"2. `응용 프로그램` 에서 `{product}` 를 엽니다. \"열 수 없습니다\" · \"확인되지 않은 개발자\" 창이 뜨면 **완료**(또는 **취소**)를 누릅니다.",
        f"3. **시스템 설정 → 개인정보 보호 및 보안** 을 열고 아래쪽의 \"{product}\" 차단 안내 옆 **그래도 열기** 를 누른 뒤, 다시 뜨는 창에서 **열기** 를 누릅니다"
        "(암호나 Touch ID 를 물을 수 있습니다). 한 번 허용하면 다음부터는 그냥 열립니다.",
        "",
        "**Windows 처음 실행 (SmartScreen)**",
        "",
        "1. 브라우저(Edge 등)가 \"일반적으로 다운로드되지 않는 파일\"이라며 막으면, 내려받기 목록의 메뉴에서 **유지** 를 고르고 이어지는 확인에서도 유지를 고릅니다.",
        "2. 설치 파일을 열었을 때 \"Windows의 PC 보호\" 창이 뜨면 **추가 정보** 를 누른 뒤 **실행** 을 누릅니다.",
        "",
    ]
    L += [
        "### 받은 파일 확인",
        "",
        "- **SHA256SUMS** — 받은 파일을 `SHA256SUMS.txt` 와 비교합니다.",
        "  - macOS: 받은 파일과 `SHA256SUMS.txt` 가 있는 폴더에서 `shasum -a 256 -c SHA256SUMS.txt --ignore-missing`",
        "  - Windows PowerShell: `Get-FileHash .\\<파일> -Algorithm SHA256` 의 값이 `SHA256SUMS.txt` 의 그 파일 줄과 같은지 봅니다.",
        "- **업데이터 서명(`.sig`)** — 업데이트 묶음(`*.app.tar.gz` · `*-setup.exe`)에는 minisign 서명이 함께 올라갑니다. "
        "앱은 내장 공개키로 서명과 서명된 판이 맞는 업데이트만 설치합니다. 직접 확인하려면 [minisign](https://jedisct1.github.io/minisign/) 으로:",
        "",
        "  ```sh",
        "  base64 --decode < <파일>.sig > <파일>.minisig      # Windows: certutil -decode <파일>.sig <파일>.minisig",
        f"  minisign -Vm <파일> -x <파일>.minisig -P {key}",
        "  ```",
        "",
        f"  공개키: `{key}`",
        "- DMG 에는 업데이터 서명이 없습니다 — `SHA256SUMS.txt` 로 확인하세요.",
        "- GitHub 빌드 출처 증명(attestation)은 제공하지 않습니다.",
        "",
        "### 이용 조건",
        "",
        f"{product} 0.12.0 이상은 ELD 의 [이용 조건]({terms})을 따릅니다. 개인·업무 용도 모두 무료로 설치·실행할 수 있고, 보증 없이 있는 그대로 제공됩니다. "
        "역공학·수정판 배포·허락 없는 재배포는 허용되지 않습니다(이 릴리스 페이지 링크를 공유하는 것과, 조직 안에서 구성원이 쓰도록 변경 없이 배포하는 것은 허용).",
        "",
        "### 오픈소스 고지",
        "",
        f"{product} 에는 오픈소스 구성요소가 들어 있으며, 각 구성요소는 자기 라이선스를 따릅니다. "
        "이름·버전·라이선스·저작권 고지와 라이선스 본문은 첨부한 `THIRD-PARTY-NOTICES.md` 에 있습니다. "
        "이용 조건의 제한은 그 라이선스가 주는 권리를 줄이지 않습니다.",
        "",
    ]
    if mpl:
        L += [
            f"아래 구성요소는 Mozilla Public License 2.0(MPL-2.0)으로 배포되며 {product} 는 이를 수정 없이 사용합니다. "
            "소스 코드는 각 원본 주소에서 받을 수 있고, MPL-2.0 본문은 `THIRD-PARTY-NOTICES.md` 에 있습니다(https://www.mozilla.org/MPL/2.0/).",
            "",
            "| 구성요소 | 버전 | 원본 소스 |",
            "|---|---|---|",
            *(f"| {name} | {ver} | {origin} |" for name, ver, origin in mpl),
            "",
        ]
    L += [
        "### English",
        "",
        "- Install: macOS `.dmg` (universal) · Windows `-setup.exe`.",
        "- The app is not signed with an Apple/Microsoft developer certificate and not notarized. macOS: move it to Applications and open it; "
        "if blocked, open System Settings → Privacy & Security and click **Open Anyway**. Windows SmartScreen: **More info** → **Run anyway**.",
        "- Verify downloads against `SHA256SUMS.txt`. Update bundles (`*.app.tar.gz`, `*-setup.exe`) carry minisign updater signatures (`.sig`) "
        f"that the app checks with its built-in public key `{key}` (see the commands above). No GitHub build attestation is published.",
        f"- Terms of use: {product} 0.12.0 and later is provided by ELD under its [terms of use]({terms}) — free for personal and business use, "
        "as is, without warranty. Reverse engineering, modified builds and redistribution without permission are not allowed "
        "(sharing this release page and unmodified distribution within your organization are).",
        "- Third-party licenses: `THIRD-PARTY-NOTICES.md`. These terms do not restrict the rights granted by those licenses."
        + (" MPL-2.0 components (" + ", ".join(f"{name} {ver}" for name, ver, _ in mpl) + ") are used unmodified; "
           "their source code is available at the origins listed above." if mpl else ""),
        "",
    ]
    return "\n".join(L)


def main():
    ap = argparse.ArgumentParser(description="릴리스 본문을 만든다")
    ap.add_argument("--tag", required=True)
    ap.add_argument("--repo", required=True, help="릴리스를 올리는 저장소(소유자/저장소) — 이용 조건 링크가 그 루트의 TERMS.md")
    ap.add_argument("--notices", required=True, help="첨부하는 THIRD-PARTY-NOTICES.md(gen-third-party.py 산출물)")
    ap.add_argument("--changelog", required=True)
    ap.add_argument("--conf", required=True)
    ap.add_argument("--out", required=True)
    a = ap.parse_args()
    text = open(a.changelog, encoding="utf-8").read()
    conf = json.load(open(a.conf, encoding="utf-8"))
    notices = open(a.notices, encoding="utf-8").read()
    body = build(a.tag, text, conf, a.repo, notices)
    with open(a.out, "w", encoding="utf-8", newline="\n") as f:
        f.write(body)
    print(body)


if __name__ == "__main__":
    sys.exit(main())
