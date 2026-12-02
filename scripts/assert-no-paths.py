#!/usr/bin/env python3
"""산출물(실행 파일·.app 폴더)에 이 컴퓨터의 경로(홈 폴더 = 사용자 이름 · 레포 위치)가 남았는지 본다 — 외부 패키지 없음.

공개 릴리스 빌드(scripts/build-app.sh)는 --remap-path-prefix 로 경로를 바꿔 적고, 빌드 뒤 이 검사로 한 군데도 없는지 확인한다.
UTF-8 과 UTF-16LE(Windows 문자열) 꼴을 모두 찾는다. 경로 끝의 `/` 는 무시한다.

사용: assert-no-paths.py <금지 경로>... -- <파일 또는 폴더>...
종료: 0 = 없음 · 1 = 있음(파일과 개수를 찍는다) · 2 = 잘못 부름(검사할 파일이 없음 · 너무 짧은 경로)
시험: scripts/test-release-scripts.py
"""
import os, sys

MIN_LEN = 4  # "/" · "/a" 처럼 짧은 경로는 어디에나 있어 판정이 안 된다


def stdout_utf8():
    for s in (sys.stdout, sys.stderr):
        try:
            s.reconfigure(encoding="utf-8")
        except Exception:
            pass


def files_under(targets):
    for t in targets:
        if os.path.isfile(t):
            yield t
        elif os.path.isdir(t):
            for d, _, names in os.walk(t):
                for n in sorted(names):
                    p = os.path.join(d, n)
                    if os.path.isfile(p) and not os.path.islink(p):
                        yield p


def main(argv):
    stdout_utf8()
    if "--" not in argv:
        print("사용: assert-no-paths.py <금지 경로>... -- <파일 또는 폴더>...", file=sys.stderr)
        return 2
    i = argv.index("--")
    needles = sorted({n.rstrip("/\\") for n in argv[:i] if n.strip()})
    targets = argv[i + 1:]
    if not needles or any(len(n) < MIN_LEN for n in needles):
        print(f"금지 경로가 없거나 너무 짧다({MIN_LEN}자 미만): {needles}", file=sys.stderr)
        return 2
    files = list(files_under(targets))
    if not files:
        print(f"검사할 파일이 없다(없는 경로·빈 폴더): {targets}", file=sys.stderr)
        return 2
    forms = []
    for n in needles:
        forms.append((n, n.encode("utf-8")))
        forms.append((n + " (UTF-16LE)", n.encode("utf-16-le")))
    found = 0
    for p in files:
        with open(p, "rb") as f:
            data = f.read()
        for label, blob in forms:
            c = data.count(blob)
            if c:
                found += c
                print(f"경로가 남았다: {p} — {label} {c}곳", file=sys.stderr)
    if found:
        print(f"이 컴퓨터의 경로 {found}곳 — 공개 빌드에 쓰지 않는다", file=sys.stderr)
        return 1
    print(f"경로 흔적 없음: 파일 {len(files)}개 · 금지 경로 {len(needles)}개")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
