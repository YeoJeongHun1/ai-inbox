# 릴리스 저장소 이사와 옛 주소 브리지 (Conoti AI 0.12.0)

0.12.0 부터 설치 파일·업데이트 목록(`latest.json`)은 **공개 릴리스 전용 저장소 `YeoJeongHun1/conoti-ai`**(소스 없음)에 올린다.
앱의 업데이트 주소도 그 저장소다(`tauri.conf.json` · `src-tauri/src/brand.rs`).

| 판 | 업데이트를 묻는 주소(앱에 박혀 있다) |
|---|---|
| 0.8.0 · 0.10.1(이름 AI Inbox) | `https://github.com/YeoJeongHun1/ai-inbox/releases/latest/download/latest.json` |
| 0.12.0 부터(Conoti AI) | `https://github.com/YeoJeongHun1/conoti-ai/releases/latest/download/latest.json` |

옛 판은 옛 주소만 안다. 그래서 옛 저장소 `ai-inbox` 의 **마지막 릴리스(브리지)** 에 새 저장소의 `latest.json` 을 그대로 둔다 —
그 목록의 내려받기 주소는 이미 새 저장소의 설치 파일을 가리키므로, 옛 판은 옛 주소로 묻고 → 새 저장소의 파일을 받아 →
**같은 공개키**로 서명을 확인하고 설치한다. 새로 설치된 0.12.0 부터는 새 주소로 묻는다.

## 사람이 하는 순서

0. **준비** — 릴리스를 만드는 맥에 `YeoJeongHun1/conoti-ai` 에 쓸 수 있는 `gh` 로그인과 업데이터 서명 키(레포 밖 파일 — 공개키가 같아야
   옛 설치본이 받는다). 0.12.x 에서는 소스 저장소의 워크플로가 저장소 비밀값(릴리스 저장소 쓰기 토큰 · 서명 키)으로 했고, 0.13.0 부터는
   어떤 워크플로도 이 비밀값을 쓰지 않는다(아래 "서명 키와 워크플로").
   `conoti-ai` 에 **첫 커밋이 있는 기본 브랜치 `main`** 이 있어야 한다 — 빈 저장소면 `gh release create … --target main` 이 실패한다.
   확인: `gh repo view YeoJeongHun1/conoti-ai --json defaultBranchRef --jq .defaultBranchRef.name` 가 `main`(2026-10-02 확인 — README 커밋 있음).
1. **새 저장소에 초안** — 맥에서 로컬 릴리스 절차(`.github/workflows/release.yml` 머리말: `scripts/build-app.sh --universal` ·
   `build-win-xwin.sh` · `sign-win.sh` · `gen-third-party.py` · `make-latest.py` · `release-notes.py`)로 자산(설치 파일 · `.sig` · `latest.json` ·
   `SHA256SUMS.txt` · 오픈소스 고지)을 만들어 `gh release create <태그> --draft --repo YeoJeongHun1/conoti-ai` 로 올린다
   (0.12.x 는 소스 저장소에 `v*` 태그를 올리면 `release.yml` 이 러너에서 같은 일을 했다). 초안의 `latest.json` 주소가 모두
   `…/conoti-ai/releases/download/<태그>/…` 인지 본다(`make-latest.py` 가 저장소 = 업데이트 주소를 확인한다).
   빌드·서명 스크립트의 개발 흔적 검사가 두 OS 모두 통과했는지 본다 — 운영 빌드는 운영 서버에만 연결한다(`scripts/assert-no-dev.py` —
   `build-app.sh` · `build-win-xwin.sh` · `sign-win.sh` 가 서명 전에 돌린다). 내부 시험 빌드(`--dev-server`)의 산출물은 어떤 릴리스에도 올리지 않는다.
2. **점검 뒤 공개** — macOS·Windows 실기 점검(`docs/WINDOWS-CHECK.md`) 뒤 `conoti-ai` 초안을 공개(Latest).
   확인: `curl -sL https://github.com/YeoJeongHun1/conoti-ai/releases/latest/download/latest.json` 의 `version` 이 0.12.0.
3. **브리지 목록 점검** — `python3 scripts/bridge-check.py https://github.com/YeoJeongHun1/conoti-ai/releases/latest/download/latest.json --download`
   (판이 0.10.1 보다 새것 · 모든 주소가 새 저장소의 그 판 · 서명 키 ID 가 앱 공개키와 같음 · 신뢰 주석의 전역 서명 통과 · 서명된 판이 **있고** = 목록의 판
   — 판이 없는 서명은 거절 · 받은 파일 서명 통과). 통과하면 올릴 명령을 출력만 한다. 저장하는 `latest.json` 은 점검한 그 바이트다(다시 받지 않는다).
4. **옛 저장소에 브리지 릴리스** — 출력된 `gh release create moved-to-conoti-ai <latest.json> --repo YeoJeongHun1/ai-inbox --target main --latest …`.
   - 자산은 `latest.json` **하나**(이름 그대로). 설치 파일을 옛 저장소에 다시 올리지 않는다.
   - 태그를 `v` 로 시작하지 않는다 — 옛 저장소의 `release.yml` 이 `v*` 태그에 돈다.
   - 확인: `curl -sL https://github.com/YeoJeongHun1/ai-inbox/releases/latest/download/latest.json` 이 3 의 목록과 같다.
5. **옛 설치본 확인** — 0.10.1 이 깔린 PC 에서 설정 → 새 버전 확인 → 0.12.0 알림 → 설치 → 다시 시작 → 이름·폴더(macOS)·훅·자동 시작·폰 연결.
6. **옛 저장소 정리** — README 를 이사 안내 한 장으로 바꾼 뒤 **보관(Archive)**. 보관한 저장소도 릴리스 자산은 그대로 받힌다
   (2026-10-02 실측: 보관된 `atom/atom` 의 `releases/latest/download/…` → 302 두 번 → 206).
   - **하지 말 것**: `ai-inbox` 저장소 삭제·이름 변경·같은 이름 재생성, 브리지 릴리스 삭제·초안으로 내리기(공개 사고 때 말고는) —
     옛 설치본은 이 주소 하나만 안다.
   - 브리지는 0.12.0 에 고정해 둬도 된다. 옛 설치본은 0.12.0 으로 올라온 뒤부터 새 주소에서 다음 판을 받는다.

## 서명 키와 워크플로

0.13.0 부터 소스 저장소의 워크플로(`release.yml` · `ci.yml` · `test-build.yml`)는 모두 수동 실행만 남기고 잡이 돌지 않는다(`if: false` —
태그·푸시·PR 이 러너를 띄우지 않는다. 시험 `src-tauri/tests/release_scripts.rs` 의 `no_workflow_holds_the_signing_key` · `no_workflow_starts_a_runner`).
업데이터 서명은 릴리스를 만드는 맥에서만 한다 — `build-app.sh`(맥 업데이트 묶음)와 `sign-win.sh`(Windows 설치 파일)가 레포 밖 파일에서 키·암호를 읽어
서명 프로세스 환경에만 넘긴다(argv·로그에 값 없음). 0.12.x 때 쓰던 저장소 비밀값(서명 키·암호 · 릴리스 저장소 쓰기 토큰)과 GitHub 환경 `release` 는
이제 어떤 워크플로도 읽지 않는다. 실기 확인용 Windows 설치 파일도 맥에서 `build-win-xwin.sh` 로 만든다(업데이터 서명 없음).

## 되돌리기

- 새 저장소 공개 뒤 결함 → 공개 이력을 덮지 않고 다음 패치 판으로 고친다. 급하면 `conoti-ai` 의 그 릴리스를 초안으로 내리고
  옛 저장소 브리지 릴리스도 초안으로 내린다 — 옛 설치본은 다시 0.10.1 을 최신으로 본다(이미 받은 사람은 그대로).
- 앱 되돌리기(macOS·Windows)는 README "이전 이름(AI Inbox)에서 넘어오기".

## 시험한 것

| 무엇 | 어떻게 | 결과 |
|---|---|---|
| 옛 판 업데이터가 브리지를 따라 새 저장소 파일을 받고 서명을 확인하나 | `src-tauri/tests/update_bridge.rs` — **실제 업데이터 플러그인**(tauri-plugin-updater, 0.8.0·0.10.1 과 같은 판)·0.10.1 인 척하는 앱·로컬 가짜 GitHub(같은 경로·302 사슬)·시험 열쇠 | 통과: 옛 주소로 묻고 → 302 → 새 저장소 주소 → 받기·서명 통과. 바뀐 파일·판 바꿔치기(서명된 판 ≠ 목록의 판)·다른 열쇠는 거절, 같은 판이면 알림 없음 |
| 브리지 목록 점검 스크립트 | `scripts/bridge-check.py` 를 지금 공개된 0.10.1 목록에(`--repo YeoJeongHun1/ai-inbox --older-than 0.8.0 --download`) | 세 플랫폼 받기·서명 통과. 기본값(새 저장소·0.10.1 기준)으로는 "새것이 아님"·"새 저장소 자산이 아님"으로 거절 |
| 실제 주소 | `curl` (읽기만, 2026-10-02) | 옛 주소 → 206(302 두 번, 0.10.1) · 새 주소 → 404(아직 릴리스 없음 — 1·2 뒤에 생긴다) · 보관 저장소 자산 → 206 |

못 한 것: 실제 GitHub 에서의 브리지 왕복(릴리스를 만들어야 해서 공개 단계로 미룬다 — 위 5), Windows 설치기 실기(`docs/WINDOWS-CHECK.md`).
릴리스는 빌드 출처 증명(`gh attestation`)을 만들지 않는다(릴리스는 로컬 스크립트로 만든다). 받은 파일은 `SHA256SUMS.txt` 와
업데이트 묶음의 업데이터 서명(`.sig`)으로 확인한다(릴리스 본문에 방법을 싣는다).
