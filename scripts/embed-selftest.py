#!/usr/bin/env python3
"""코노티 창(웹뷰 셸) 자체 시험 — 개발 서버 기능 빌드의 앱을 로컬 가짜 서버와 함께 돌려, 진짜 웹뷰(macOS WKWebView · Windows WebView2)에서
이동·새 창 판정과 주입이 그대로 도는지 확인한다. 로그인·서버·실제 사용자 데이터는 쓰지 않는다(앱의 자체 시험 모드는 DB·트레이·수집을 열지 않는다).

사용:
  python3 scripts/embed-selftest.py <앱 실행 파일> [--out 결과.json] [--timeout 150]
  python3 scripts/embed-selftest.py --serve            # 시험 페이지만 띄우고 주소를 찍는다(손으로 볼 때)

  - 앱 실행 파일: 기능 `dev-server` 로 만든 것 — `cargo build --features dev-server` 의 `target/debug/ai-inbox(.exe)` 또는
    `scripts/build-app.sh --dev-server` 의 `.app/Contents/MacOS/ai-inbox`. 공개 릴리스 빌드에는 자체 시험 모드가 없다(그냥 앱이 뜬다 —
    공개 빌드로 돌리지 마라).
  - 127.0.0.1 임시 포트에 시험 페이지(`/app/` · `/app/frame.html` · `/app/next.html` · `/app/embed-ended`)를 띄우고 앱을
    AI_INBOX_EMBED_SELFTEST=1 · …_URL=http://127.0.0.1:<포트>/app/?embed=desktop · …_OUT=<결과> 로 실행한다. 페이지가 시나리오
    (주입 확인 → IPC → 하위 프레임 → 앱 자산 출처 하위 프레임 → window.open 9종(시스템 브라우저로 갈 것은 횟수 제한 간격을 두고, 끝의
    둘은 연달아 — 두 번째가 횟수 제한) → 같은 창 바깥 이동 2종 → 새로고침 → 다음 문서 → 보고 → 끝 화면)를 돌고, 앱이 판정을 결과 JSON 에
    쓰고 끝난다. 앱 자산 출처(`tauri://localhost` · `http(s)://tauri.localhost`) 하위 프레임이 열려 앱 화면이 앱 명령을 부르면
    `app_frame_no_ipc` 가 실패한다 — Windows 에서 코노티 창을 켜기 전에 이 확인이 Windows 러너에서 통과해야 한다(embed/mod.rs 해제 조건).
  - 웹 스모크(실제 개발 서버 웹 — 이 스크립트를 쓰지 않는다): AI_INBOX_EMBED_SELFTEST=1 · …_URL=https://<개발 서버>/app/?embed=desktop ·
    …_OUT=<결과> 로 개발 서버 기능 빌드를 직접 실행한다(embed/selftest.rs 머리 주석).
  - 종료 코드: 0 = 모든 확인 통과 · 1 = 실패한 확인이 있음 · 2 = 실행 오류(앱이 결과를 남기지 않음·시간 초과 등)
외부 패키지 없음. 창이 실제로 뜨므로 화면이 있는 러너(macOS·Windows)에서 돌린다.
"""
import argparse, http.server, json, os, socketserver, subprocess, sys, tempfile, threading, time

for _stream in (sys.stdout, sys.stderr):
    try:
        _stream.reconfigure(encoding="utf-8", errors="replace")
    except (AttributeError, ValueError):
        pass

INDEX = r"""<!doctype html><html><head><meta charset="utf-8"><title>selftest</title></head><body><p>코노티 창 자체 시험</p>
<script>
(async function () {
  const S = window.sessionStorage;
  const R = JSON.parse(S.getItem('st.report') || '{}');
  const save = () => S.setItem('st.report', JSON.stringify(R));
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
  const g = window.__CONOTI_EMBED__;
  const step = S.getItem('st.step') || 'first';
  if (step === 'first') {
    if (g) {
      R.main = { present: true, v: g.v, access: g.access_token, refresh: g.refresh_token };
      try { delete window.__CONOTI_EMBED__; } catch (e) {}
      R.main.removed = window.__CONOTI_EMBED__ === undefined;
    } else {
      R.main = { present: false };
    }
    R.origin = location.origin;
    R.frozen_proto = Object.isFrozen(Object.prototype);
    R.ua = navigator.userAgent;
    const ti = window.__TAURI_INTERNALS__;
    if (!ti || typeof ti.invoke !== 'function') R.ipc = 'absent';
    else {
      try { await ti.invoke('selftest_ping'); R.ipc = 'allowed'; } catch (e) { R.ipc = 'rejected'; }
    }
    R.frames = {};
    window.addEventListener('message', (ev) => {
      if (ev.data && ev.data.st_frame) { R.frames[ev.data.st_frame] = { present: !!ev.data.present, origin: ev.data.origin }; save(); }
    });
    for (const src of ['/app/frame.html?n=same', '__CROSS__/app/frame.html?n=cross']) {
      const f = document.createElement('iframe');
      f.src = src;
      document.body.appendChild(f);
    }
    // 앱 자산 출처(앱 명령 ACL 을 건너뛰는 로컬 출처) — 하위 프레임으로 열리면 앱 화면이 앱 명령을 부른다(앱이 처리기 앞에서 센다)
    for (const src of ['tauri://localhost/', 'http://tauri.localhost/', 'https://tauri.localhost/']) {
      const f = document.createElement('iframe');
      f.src = src;
      document.body.appendChild(f);
    }
    R.app_frames = true;
    await sleep(3000);
    R.open_null = true;
    // [주소, 다음까지 기다림(ms)] — 시스템 브라우저로 갈 것은 횟수 제한(1.5초) 넘게 띄우고, 끝의 burst 둘은 연달아(두 번째 = throttled)
    for (const [u, wait] of [['https://example.com/selftest', 2000], ['mailto:someone@example.com', 2000], ['tel:+821000000000', 300],
                             ['https://example.com/cb#code=abc', 200], ['http://example.com/', 200], ['javascript:void(0)', 200],
                             ['file:///etc/hosts', 2000], ['https://example.com/burst', 0], ['https://example.com/burst', 300]]) {
      let w = null;
      try { w = window.open(u, '_blank'); } catch (e) {}
      if (w) R.open_null = false;
      await sleep(wait);
    }
    save();
    location.href = '/outside';
    await sleep(800);
    location.href = 'https://example.org/x';
    await sleep(800);
    R.still_here = true;
    S.setItem('st.step', 'reload');
    save();
    location.reload();
    return;
  }
  if (step === 'reload') {
    R.reload = { present: !!g };
    S.setItem('st.step', 'next');
    save();
    location.href = '/app/next.html';
  }
})();
</script></body></html>"""

FRAME = r"""<!doctype html><meta charset="utf-8"><script>
parent.postMessage({ st_frame: new URLSearchParams(location.search).get('n'), present: typeof window.__CONOTI_EMBED__ !== 'undefined', origin: location.origin }, '*');
</script>"""

NEXT = r"""<!doctype html><html><head><meta charset="utf-8"><title>next</title></head><body><script>
(function () {
  const S = window.sessionStorage;
  const R = JSON.parse(S.getItem('st.report') || '{}');
  R.next = { present: typeof window.__CONOTI_EMBED__ !== 'undefined' };
  S.setItem('st.report', JSON.stringify(R));
  document.title = 'selftest:' + JSON.stringify(R);
  setTimeout(() => location.replace('/app/embed-ended?r=logout'), 800);
})();
</script></body></html>"""

ENDED = """<!doctype html><meta charset="utf-8"><title>ended</title><p>로그인이 끝났어요 — Conoti AI 에서 다시 열어 주세요</p>"""


def make_server():
    served = []

    class H(http.server.BaseHTTPRequestHandler):
        def log_message(self, *a):
            pass

        def do_GET(self):
            path = self.path.split("?", 1)[0]
            served.append(path)
            port = self.server.server_address[1]
            body = {
                "/app": INDEX, "/app/": INDEX, "/app/index.html": INDEX,
                "/app/frame.html": FRAME, "/app/next.html": NEXT, "/app/embed-ended": ENDED,
            }.get(path)
            if body is None:
                self.send_response(404)
                self.send_header("Content-Length", "0")
                self.end_headers()
                return
            data = body.replace("__CROSS__", f"http://localhost:{port}").encode("utf-8")
            self.send_response(200)
            self.send_header("Content-Type", "text/html; charset=utf-8")
            self.send_header("Cache-Control", "no-store")
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)

    class S(socketserver.ThreadingMixIn, http.server.HTTPServer):
        daemon_threads = True

    srv = S(("127.0.0.1", 0), H)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    return srv, served


def main(argv):
    ap = argparse.ArgumentParser(description="코노티 창 자체 시험")
    ap.add_argument("app", nargs="?")
    ap.add_argument("--out")
    ap.add_argument("--timeout", type=int, default=150)
    ap.add_argument("--serve", action="store_true")
    a = ap.parse_args(argv)
    srv, served = make_server()
    port = srv.server_address[1]
    url = f"http://127.0.0.1:{port}/app/?embed=desktop"
    if a.serve:
        print(f"시험 페이지: {url}  (Ctrl+C 로 끝)")
        try:
            while True:
                time.sleep(1)
        except KeyboardInterrupt:
            return 0
    if not a.app or not os.path.isfile(a.app):
        print("앱 실행 파일을 주세요(기능 dev-server 빌드)", file=sys.stderr)
        return 2
    out = a.out or os.path.join(tempfile.mkdtemp(prefix="embed-selftest-"), "result.json")
    if os.path.exists(out):
        os.remove(out)
    env = {**os.environ, "AI_INBOX_EMBED_SELFTEST": "1", "AI_INBOX_EMBED_SELFTEST_URL": url, "AI_INBOX_EMBED_SELFTEST_OUT": out}
    t0 = time.time()
    p = subprocess.Popen([a.app], env=env)
    try:
        rc = p.wait(timeout=a.timeout)
    except subprocess.TimeoutExpired:
        p.kill()
        print(f"시간 초과({a.timeout}초) — 앱이 끝나지 않았습니다", file=sys.stderr)
        return 2
    finally:
        srv.shutdown()
    print(f"앱 종료 코드 {rc} · {time.time() - t0:.1f}초 · 가짜 서버가 준 경로 {sorted(set(served))}")
    if not os.path.exists(out):
        print("앱이 결과를 남기지 않았습니다(공개 릴리스 빌드였거나 자체 시험 설정 오류 — 종료 코드 2 면 설정 오류)", file=sys.stderr)
        return 2
    with open(out, encoding="utf-8") as f:
        res = json.load(f)
    for k, v in res.get("checks", {}).items():
        print(f"[{'통과' if v else '실패'}] {k}")
    rep = res.get("report") or {}
    print(f"[관찰] 플랫폼 {res.get('platform')} · IPC {rep.get('ipc')} · Object.prototype 고정 {rep.get('frozen_proto')} · 하위 프레임 {rep.get('frames')}")
    print(f"[관찰] 이동 {[(n['decision'], n['url']) for n in res.get('navs', [])]}")
    print(f"[관찰] 새 창 {[(n['decision'], n['url']) for n in res.get('new_windows', [])]}")
    print(f"결과 파일: {out}")
    ok = bool(res.get("ok")) and rc == 0
    print("모든 확인 통과" if ok else "실패한 확인이 있습니다")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
