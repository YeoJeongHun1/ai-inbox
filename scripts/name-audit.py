#!/usr/bin/env python3
"""개명(AI Inbox → Conoti AI) 잔존 점검 — 옛 이름이 남은 곳이 전부 **의도된 유지 항목**인지 허용 목록으로 본다.

사용: python3 scripts/name-audit.py [--all]   (레포 루트에서도·어디서든. --all 은 줄마다 다 보인다)
- `AI Inbox`·`AI-Inbox`(제품 이름): 파일별 허용 규칙 — 옛 머리말 읽기 호환·이행 코드와 그 시험·기준값·역사 기록·문서의 개명 안내 줄만.
  화면·알림 코드(src/components 등)에 새로 들어가면 실패한다.
- `ai-inbox`(소문자 — 유지 이름들): 줄의 모양으로 분류(identifier·실행 파일·채널 이름·설정 백업 파일·localStorage 키·패키지 이름·
  옛 저장소 주소·벡터 시드 라벨·대체 폴더). 어디에도 안 맞으면 실패한다.
허용 목록 밖이 하나라도 있으면 종료 코드 1. 외부 패키지 없음.
"""
import os, re, subprocess, sys
from collections import defaultdict

sys.dont_write_bytecode = True
ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))

PRODUCT = re.compile(r"AI[ -]Inbox")
# 문서에서 옛 이름이 나와도 되는 줄: 개명 안내·옛 경로 설명
DOC_NOTE = re.compile(r"이전 이름|옛|0\.11 이하|당시 이름|formerly|Existing AI Inbox|LEGACY|AI Inbox\.app|\\AI Inbox\\|이름 AI Inbox|\(AI Inbox\)|\"AI Inbox\" 없음")

# (경로 정규식, 판정 — "file" 이면 파일 전체 허용, 정규식이면 그 줄만, 이유)
PRODUCT_RULES = [
    (r"^CHANGELOG\.md$", "file", "역사 기록(지난 판 절) · 0.12.0 개명 안내"),
    (r"^docs/remote-vectors\.json$", "file", "계정 연결 기준값 — 바이트 불변(_about 포함)"),
    (r"^src-tauri/src/relay/remote_vectors\.rs$", "file", "기준값을 글자 그대로 다시 만드는 시험(_about)"),
    (r"^src-tauri/tests/fixtures/", "file", "옛 판 기준선(v14 스키마 등)"),
    (r"^src-tauri/src/conoti\.rs$", "file", "옛 세션 머리말(LEGACY_*) — 기록에 영구히 남아 계속 읽는다"),
    (r"^src/headers\.ts$", "file", "옛 폰 답 머리말(화면 쪽 읽기 호환)"),
    (r"^tests/headers\.test\.ts$", "file", "옛 머리말 읽기 시험"),
    (r"^src-tauri/src/(text|ingest)\.rs$", "file", "옛 머리말·옛 대기 훅 안내가 든 기록을 읽는 시험"),
    (r"^src-tauri/src/brand\.rs$", "file", "LEGACY_PRODUCT 상수(읽기 호환 전용)"),
    (r"^src-tauri/src/(rename|install|lib)\.rs$", "file", "이행 코드(자동 시작 이름·훅 경로·macOS 앱 폴더 이름)와 그 시험의 옛 경로 예시"),
    (r"^src-tauri/src/relay/account_file_tests\.rs$", "file", "옛 문구가 다시 나오지 않는지 보는 부정 단언"),
    (r"^src-tauri/src/update\.rs$", re.compile(r"이전 이름 AI Inbox"), "바뀐 점 첫머리에 개명 안내가 있는지 보는 시험"),
    (r"^src-tauri/tests/(rename_autostart|autostart_plist|update_bridge)\.rs$", "file", "이행·브리지 시험"),
    (r"^src-tauri/windows/hooks\.nsh$", "file", "Windows 설치기 훅 — 옛 설치(이름·키)를 찾아 정리"),
    (r"^scripts/bridge-check\.py$", "file", "옛 저장소 브리지 릴리스 안내 문구"),
    (r"^(README|SECURITY|CLAUDE)\.md$|^docs/[^/]+\.md$|^LICENSE$", DOC_NOTE, "문서의 개명 안내·옛 경로 설명(LICENSE 의 0.10.1 까지 MIT 배포분 안내 포함)"),
]

LOWER = re.compile(r"ai-inbox")
LOWER_RULES = [  # (줄 정규식, 분류) — 위에서부터 첫 일치
    (re.compile(r"com\.yeojeonghun\.ai-inbox"), "identifier(데이터 폴더·단일 실행·알림 권한) — 영구 유지"),
    (re.compile(r"settings\.json\.ai-inbox-"), "settings.json 백업·임시 파일 이름 — 유지"),
    (re.compile(r"YeoJeongHun1/ai-inbox"), "옛 저장소 주소(옛 판 업데이트 주소·브리지) — 유지"),
    (re.compile(r"ai-inbox remote-vectors v1"), "기준값 시드 라벨 — 불변"),
    (re.compile(r"['\"`]ai-inbox\.[a-zA-Z*]"), "localStorage 키 — 유지"),
    (re.compile(r"\[ai-inbox\]"), "진단 로그 머리표(내부, 화면에 안 보임)"),
    (re.compile(r"server:ai-inbox|--scope user ai-inbox|source=\\?\"ai-inbox|SERVER_NAME|mcpServers|\"ai-inbox\":\{|채널 이름 `ai-inbox`|channel name|`ai-inbox` channel|claude mcp (add|remove)"), "채널(MCP) 서버 이름 — 유지"),
    (re.compile(r"name = \"ai-inbox\"|\"name\": \"ai-inbox\"|CARGO_PKG_NAME|mainBinaryName|\"ai-inbox\" \}|BIN_NAMES|\[\"ai-inbox\", \"ai-inbox\.exe\"\]"), "패키지·실행 파일 이름 설정 — 유지"),
    (re.compile(r"ai-inbox(\.exe|\.EXE)?(\"|'|`|\s|$|\)|,|\\| hook| wake| channel)|/ai-inbox\b|\\ai-inbox\b|CARGO_BIN_EXE_ai-inbox|>ai-inbox<|\bai-inbox (hook|wake|channel|ingest-once|hook-status|install-hooks|uninstall-hooks)|ai-inbox\(\.exe\)"), "실행 파일 이름(훅 명령·경로·명령줄) — 유지"),
    (re.compile(r"~/\.ai-inbox|\.ai-inbox/|\.cache/ai-inbox"), "대체 데이터·개발용 비밀·캐시 폴더 — 유지"),
    (re.compile(r"\(#[^)\s]*ai-inbox"), "문서 안 제목 링크(앵커)"),
]


def tracked():
    out = subprocess.run(["git", "ls-files", "--cached", "--others", "--exclude-standard"], cwd=ROOT, capture_output=True, text=True, check=True).stdout
    return [p for p in out.splitlines() if os.path.isfile(os.path.join(ROOT, p))]


def lines(path):
    try:
        with open(os.path.join(ROOT, path), encoding="utf-8-sig") as f:
            return f.read().splitlines()
    except (UnicodeDecodeError, OSError):
        return []


def main():
    show_all = "--all" in sys.argv
    bad = []
    product = defaultdict(lambda: [0, set()])
    lower = defaultdict(lambda: [0, set()])
    for path in tracked():
        if path == "scripts/name-audit.py":
            continue  # 이 파일 자체(규칙 글)
        if path.startswith("src-tauri/icons/") or path.endswith((".png", ".icns", ".ico", ".svg", ".lock")) or path == "package-lock.json":
            if path.endswith(".lock") or path == "package-lock.json":
                pass  # 잠금 파일의 패키지 이름은 아래 소문자 규칙으로 센다
            else:
                continue
        for n, line in enumerate(lines(path), 1):
            if PRODUCT.search(line):
                reason = None
                for pat, rule, why in PRODUCT_RULES:
                    if re.search(pat, path) and (rule == "file" or rule.search(line)):
                        reason = why
                        break
                if reason is None:
                    bad.append(f"{path}:{n}: 제품 이름 — {line.strip()[:140]}")
                else:
                    product[reason][0] += 1
                    product[reason][1].add(path)
                    if show_all:
                        print(f"  [유지] {path}:{n}: {line.strip()[:120]}")
            for m in LOWER.finditer(line):
                seg = line[max(0, m.start() - 40): m.end() + 40]
                cat = next((c for rx, c in LOWER_RULES if rx.search(seg)), None)
                if cat is None:
                    bad.append(f"{path}:{n}: ai-inbox — {line.strip()[:140]}")
                else:
                    lower[cat][0] += 1
                    lower[cat][1].add(path)

    def table(title, d):
        print(f"\n### {title}\n\n| 유지 이유 | 건수 | 파일 |\n|---|---|---|")
        for why, (cnt, files) in sorted(d.items(), key=lambda x: -x[1][0]):
            fl = sorted(files)
            print(f"| {why} | {cnt} | {', '.join(fl[:4])}{f' 외 {len(fl) - 4}' if len(fl) > 4 else ''} |")

    table("`AI Inbox`·`AI-Inbox` (제품 이름)", product)
    table("`ai-inbox` (소문자 유지 이름)", lower)
    if bad:
        print(f"\n허용 목록 밖 {len(bad)}건:")
        for b in bad:
            print("  " + b)
        sys.exit(1)
    print("\n허용 목록 밖: 0건")


if __name__ == "__main__":
    main()
