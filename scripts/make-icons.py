#!/usr/bin/env python3
"""Conoti AI 데스크톱 아이콘 생성기 — 코노티 앱 아이콘(iOS 1024, 전면 정사각)에서 앱·트레이 아이콘 전부를 만든다.

쓰는 도구: ImageMagick 7(`magick`) · librsvg(`rsvg-convert`) · macOS `iconutil`. 외부 파이썬 패키지 없음.
사용: python3 scripts/make-icons.py <코노티 Icon-App-1024x1024@1x.png> [--out <레포 뿌리>] [--keep-work <중간 산출물 폴더>]
같은 원본이면 다시 돌려도 바이트가 같다.

원본은 크림 바탕 위 나무 둥근 사각(그림자 포함)이라 그대로 쓰지 않는다 — 나무 판만 잘라 새 모양을 씌운다.
좌표(판 경계·핀·반짝이)는 그 원본 한 장에 맞춘 값이라 원본 SHA-256 이 다르면 멈춘다.

만드는 것(파일 목록·여백 규칙은 이전 아이콘과 같다):
- macOS 판(여백): 1024 캔버스에 824 몸체(가운데) · 슈퍼타원(n=5, 반경 약 22.4% 상당) · 아래로 옅은 그림자
  → icon.icns · icon.png(512) · 128x128@2x · 128x128 · 64x64 · assets/app-icon.png(1024 원판)
- 꽉 찬 판(여백 없음): icon.ico(16·24·32·48·64·128·256) · 32x32.png · Square*Logo · StoreLogo
  — 48px 이하는 판을 'C' 쪽으로 당겨 자른 판(C 가 더 크게)
- 트레이: macOS 템플릿 44px(검정 + 알파, 'C' 종이 + 반짝이 실루엣) · Windows·리눅스 컬러 32px(꽉 찬 작은 판)
  상태 표시는 그림에 넣는다 — 작업 중 = 오른쪽 위 작은 점 · 응답 필요 = 큰 점 + 고리 · 끊김 = 흐림 + 사선(둘레를 비운다)
"""
import argparse, hashlib, math, os, shutil, subprocess, sys, tempfile

SOURCE_SHA256 = "ee24400983ca9df467c156f7604df88d696c3a9d3c96dc2e1a54f9b0f998808e"
ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
W = 1024
TILE = (76, 77, 873, 868)          # 나무 판 안쪽(x, y, w, h) — 판 경계 73..951 × 74..947 에서 3px 안
TILE_SMALL = (140, 156, 720, 720)  # 작은 크기용 — 'C'·핀·반짝이(232..753 × 198..834)를 남기고 판을 당겨 자른 것
PIN = (530, 272, 72)               # 핀 원판(중심 x, y, 반경 — 옆면·그림자까지)
PAPER_BOX = (200, 170, 700, 870)
PIN_BOX = (420, 180, 640, 380)
SPARK_BOX = (620, 450, 770, 610)

# PNG 에 만든 시각을 남기지 않는다 — 다시 돌려도 바이트가 같게
NO_DATE = ("-strip", "-define", "png:exclude-chunk=date,time")
INK = (58, 44, 32)
CREAM = (255, 253, 246)
GREEN = (95, 138, 88)
AMBER = (192, 130, 46)
BRICK = (177, 73, 47)


def run(cmd, data=None):
    return subprocess.run(cmd, input=data, capture_output=True, check=True).stdout


def magick(*args):
    run(["magick", *map(str, args)])


# ---------- 모양 ----------

def superellipse_svg(size, inset, n=5.0, steps=720):
    """가로세로 size 캔버스, 가장자리 inset 안쪽에 |x|^n+|y|^n=1 모양(흰색). n=5 면 대각선 깎임이 반경 22.4% 둥근 사각과 같다."""
    a = (size - 2 * inset) / 2
    c = size / 2
    pts = []
    for i in range(steps):
        t = 2 * math.pi * i / steps
        ct, st = math.cos(t), math.sin(t)
        x = c + a * math.copysign(abs(ct) ** (2 / n), ct)
        y = c + a * math.copysign(abs(st) ** (2 / n), st)
        pts.append(f"{x:.3f},{y:.3f}")
    return (f'<svg xmlns="http://www.w3.org/2000/svg" width="{size}" height="{size}" viewBox="0 0 {size} {size}">'
            f'<path d="M {" L ".join(pts)} Z" fill="#fff"/></svg>')


def render_svg(svg, size, out, work):
    p = os.path.join(work, f"_{size}_{hashlib.sha1(svg.encode()).hexdigest()[:10]}.svg")
    with open(p, "w") as f:
        f.write(svg)
    run(["rsvg-convert", "-w", str(size), "-h", str(size), "-o", out, p])


def shaped(src_png, box, size, work, name, inset=0):
    """원본에서 box 를 잘라 size 로 줄이고 슈퍼타원 마스크를 씌운다(투명 바탕 RGBA)."""
    x, y, w, h = box
    body = os.path.join(work, f"{name}_body.png")
    magick(src_png, "-crop", f"{w}x{h}+{x}+{y}", "+repage", "-filter", "Lanczos", "-resize", f"{size}x{size}!", body)
    mask = os.path.join(work, f"{name}_mask.png")
    render_svg(superellipse_svg(size, inset), size, mask, work)
    out = os.path.join(work, f"{name}.png")
    magick(body, "(", mask, "-alpha", "extract", ")", "-alpha", "off", "-compose", "CopyOpacity", "-composite", out)
    return out, mask


def mac_master(src_png, work):
    body, mask = shaped(src_png, TILE, 824, work, "mac_body")
    out = os.path.join(work, "mac1024.png")
    # 그림자: 잉크색 28% · 아래로 8px · 흐림 10 (이전 아이콘과 같은 느낌)
    magick("-size", "1024x1024", "xc:none",
           "(", mask, "-alpha", "extract", "-background", "rgb(%d,%d,%d)" % INK, "-alpha", "shape", ")",
           "-geometry", "+100+108", "-compose", "over", "-composite",
           "-channel", "A", "-evaluate", "multiply", "0.28", "+channel", "-blur", "0x10",
           body, "-geometry", "+100+100", "-compose", "over", "-composite", out)
    return out


def write_ico(pngs, out):
    """PNG 항목만 든 ICO(Vista 이후 표준 — 이전 아이콘과 같은 형식). magick 은 256 미만을 BMP 로 써 용량이 두세 배가 된다"""
    import struct
    blobs = []
    for p in pngs:
        with open(p, "rb") as f:
            data = f.read()
        w, h = struct.unpack(">II", data[16:24])  # IHDR
        blobs.append((w, h, data))
    head = struct.pack("<HHH", 0, 1, len(blobs))
    offset = 6 + 16 * len(blobs)
    entries, body = b"", b""
    for w, h, data in blobs:
        entries += struct.pack("<BBBBHHII", w % 256, h % 256, 0, 0, 1, 32, len(data), offset + len(body))
        body += data
    with open(out, "wb") as f:
        f.write(head + entries + body)


def png32(src, size, out, sharpen=False):
    args = [src, "-filter", "Lanczos", "-resize", f"{size}x{size}"]
    if sharpen:
        args += ["-unsharp", "0x0.6+0.6+0.01"]
    magick(*args, *NO_DATE, "PNG32:" + out)


# ---------- 픽셀 셈(작은 그림) ----------

def load_rgba(path):
    w, h = map(int, run(["magick", "identify", "-format", "%w %h", path]).split())
    raw = run(["magick", path, "-depth", "8", "rgba:-"])
    px = [[raw[i], raw[i + 1], raw[i + 2], raw[i + 3] / 255.0] for i in range(0, len(raw), 4)]
    return w, h, px


def save_rgba(w, h, px, out):
    buf = bytearray()
    for r, g, b, a in px:
        buf += bytes([max(0, min(255, round(r))), max(0, min(255, round(g))), max(0, min(255, round(b))), max(0, min(255, round(a * 255)))])
    run(["magick", "-size", f"{w}x{h}", "-depth", "8", "rgba:-", *NO_DATE, "PNG32:" + out], bytes(buf))


def coverage(w, h, inside, ss=8):
    """픽셀마다 모양이 덮는 비율(ss×ss 표본)"""
    cov = []
    for y in range(h):
        for x in range(w):
            n = 0
            for j in range(ss):
                for i in range(ss):
                    if inside(x + (i + 0.5) / ss, y + (j + 0.5) / ss):
                        n += 1
            cov.append(n / (ss * ss))
    return cov


def disk(cx, cy, r):
    return lambda x, y: (x - cx) ** 2 + (y - cy) ** 2 <= r * r


def ring(cx, cy, r0, r1):
    return lambda x, y: r0 * r0 <= (x - cx) ** 2 + (y - cy) ** 2 <= r1 * r1


def segment(x0, y0, x1, y1, hw):
    dx, dy = x1 - x0, y1 - y0
    L2 = dx * dx + dy * dy

    def f(x, y):
        t = max(0.0, min(1.0, ((x - x0) * dx + (y - y0) * dy) / L2))
        px, py = x0 + t * dx - x, y0 + t * dy - y
        return px * px + py * py <= hw * hw
    return f


def over(px, cov, rgb, alpha=1.0):
    """색 rgb 를 덮음 비율만큼 위에 얹는다(비-premultiplied over)"""
    for i, c in enumerate(cov):
        a = c * alpha
        if a <= 0:
            continue
        r, g, b, da = px[i]
        oa = a + da * (1 - a)
        if oa <= 0:
            continue
        px[i] = [(rgb[k] * a + [r, g, b][k] * da * (1 - a)) / oa for k in range(3)] + [oa]


def erase(px, cov):
    for i, c in enumerate(cov):
        if c > 0:
            px[i][3] *= (1 - c)


# ---------- 트레이 실루엣 ----------

def keep(buf, x0, y0, x1, y1):
    out = bytearray(W * W)
    for y in range(y0, y1 + 1):
        out[y * W + x0: y * W + x1 + 1] = buf[y * W + x0: y * W + x1 + 1]
    return out


def gray_save(buf, out):
    run(["magick", "-size", f"{W}x{W}", "-depth", "8", "gray:-", out], bytes(buf))


def silhouette(src_png, work):
    """'C' 종이 두 장(핀 포함, 틈 없이 한 덩어리) + 반짝이 — 1024 흑백 마스크. 두 장 사이 틈을 내 보면 44px 에서 체크 표시처럼 보여 'C' 가 흐려졌다"""
    raw = run(["magick", src_png, "-depth", "8", "rgb:-"])
    paper = bytearray(W * W); pin = bytearray(W * W); spark = bytearray(W * W)
    x0, y0, w, h = TILE
    for y in range(y0, y0 + h):
        for x in range(x0, x0 + w):
            i = y * W + x
            r, g, b = raw[3 * i], raw[3 * i + 1], raw[3 * i + 2]
            if r > 150 and g < 110 and b < 100 and r - g > 70:
                pin[i] = 255
            elif g > r + 5 and g > b + 20:
                spark[i] = 255
            elif r > 195 and g > 180 and b > 140 and (r - b) < 75:
                paper[i] = 255
    paper = keep(paper, *PAPER_BOX); pin = keep(pin, *PIN_BOX); spark = keep(spark, *SPARK_BOX)
    union = bytearray(max(a, b) for a, b in zip(paper, pin))
    gray_save(union, os.path.join(work, "s_union.png"))
    gray_save(spark, os.path.join(work, "s_spark.png"))
    cx, cy, r = PIN
    c_paper = os.path.join(work, "s_c.png")
    magick(os.path.join(work, "s_union.png"), "-fill", "white", "-draw", f"circle {cx},{cy} {cx},{cy + r}",
           "-morphology", "Close", "Disk:16", c_paper)
    c_spark = os.path.join(work, "s_s.png")
    magick(os.path.join(work, "s_spark.png"), "-morphology", "Close", "Disk:4", c_spark)
    out = os.path.join(work, "silhouette.png")
    magick(c_paper, c_spark, "-compose", "lighten", "-composite", out)
    return out


def template_base(sil, work, height=35, cx=22.0, cy=22.0, size=44):
    """실루엣을 높이 height 로 줄여 size 캔버스 가운데에 — 알파만 의미 있는 검정 그림"""
    bb = run(["magick", sil, "-format", "%@", "info:"]).decode()  # WxH+X+Y
    wh, x, y = bb.split("+")
    bw, bh = map(int, wh.split("x"))
    x, y = int(x), int(y)
    s = height / bh
    tw = round(bw * s)
    ox = round(cx - tw / 2)
    oy = round(cy - height / 2)
    out = os.path.join(work, f"tmpl_base_{size}.png")
    magick("-size", f"{size}x{size}", "xc:none",
           "(", sil, "-crop", f"{bw}x{bh}+{x}+{y}", "+repage", "-filter", "Lanczos", "-resize", f"{tw}x{height}!",
           "-background", "black", "-alpha", "shape", ")",
           "-geometry", f"+{ox}+{oy}", "-compose", "over", "-composite", "PNG32:" + out)
    return out


def mac_tray(base_png, outdir):
    w, h, base = load_rgba(base_png)
    for p in base:
        p[0] = p[1] = p[2] = 0
    def clone():
        return [list(p) for p in base]
    # 쉼
    idle = clone()
    # 작업 중: 오른쪽 위 작은 점(둘레 1.75px 비움)
    work_ = clone()
    erase(work_, coverage(w, h, disk(36, 8, 6.25)))
    over(work_, coverage(w, h, disk(36, 8, 4.5)), (0, 0, 0))
    # 응답 필요: 큰 점 + 고리(둘레 비움)
    need = clone()
    erase(need, coverage(w, h, disk(35, 9, 9.75)))
    over(need, coverage(w, h, disk(35, 9, 4.75)), (0, 0, 0))
    over(need, coverage(w, h, ring(35, 9, 6.25, 8.25)), (0, 0, 0))
    # 끊김: 흐림 + 사선(둘레 비움)
    off = clone()
    for p in off:
        p[3] *= 0.42
    erase(off, coverage(w, h, segment(6, 5, 38.5, 38.5, 3.6)))
    over(off, coverage(w, h, segment(6, 5, 38.5, 38.5, 1.8)), (0, 0, 0))
    outs = {}
    for name, px in (("idle", idle), ("working", work_), ("needs-reply", need), ("offline", off)):
        for p in px:
            p[0] = p[1] = p[2] = 0
        o = os.path.join(outdir, f"tray-mac-{name}@2x.png")
        save_rgba(w, h, px, o)
        outs[name] = o
    return outs


def color_tray(base_png, outdir):
    w, h, base = load_rgba(base_png)
    def clone():
        return [list(p) for p in base]
    idle = clone()
    work_ = clone()
    over(work_, coverage(w, h, disk(26, 6, 5.25)), CREAM)
    over(work_, coverage(w, h, disk(26, 6, 3.4)), GREEN)
    need = clone()
    over(need, coverage(w, h, disk(23.5, 8, 8.0)), CREAM)
    over(need, coverage(w, h, ring(23.5, 8, 2.1, 6.1)), AMBER)
    off = clone()
    for p in off:
        lum = 0.299 * p[0] + 0.587 * p[1] + 0.114 * p[2]
        g = lum * 0.75 + 20
        p[0], p[1], p[2] = g + 4, g + 1, g - 3
        p[3] *= 0.7
    over(off, coverage(w, h, segment(4, 4, 28, 28, 3.3)), CREAM)
    over(off, coverage(w, h, segment(4, 4, 28, 28, 1.7)), BRICK)
    outs = {}
    for name, px in (("idle", idle), ("working", work_), ("needs-reply", need), ("offline", off)):
        o = os.path.join(outdir, f"tray-win-{name}-32.png")
        save_rgba(w, h, px, o)
        outs[name] = o
    return outs


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("source")
    ap.add_argument("--out", default=ROOT, help="레포 뿌리(기본: 이 스크립트의 레포)")
    ap.add_argument("--keep-work", help="중간 산출물을 남길 폴더")
    args = ap.parse_args()
    with open(args.source, "rb") as f:
        sha = hashlib.sha256(f.read()).hexdigest()
    if sha != SOURCE_SHA256:
        sys.exit(f"원본이 다르다(sha256 {sha}) — 좌표를 이 원본에 맞춰 다시 재야 한다")
    for tool in ("magick", "rsvg-convert", "iconutil"):
        if not shutil.which(tool):
            sys.exit(f"{tool} 이 없다")
    icons = os.path.join(args.out, "src-tauri", "icons")
    tray_dir = os.path.join(icons, "tray")
    os.makedirs(tray_dir, exist_ok=True)
    work = args.keep_work or tempfile.mkdtemp(prefix="conoti-icons-")
    os.makedirs(work, exist_ok=True)
    src = os.path.join(work, "src.png")
    magick(args.source, "-alpha", "off", "-colorspace", "sRGB", "-type", "TrueColor", src)

    # macOS 판
    mac = mac_master(src, work)
    magick(mac, *NO_DATE, "PNG32:" + os.path.join(args.out, "assets", "app-icon.png"))
    png32(mac, 512, os.path.join(icons, "icon.png"))
    png32(mac, 256, os.path.join(icons, "128x128@2x.png"))
    png32(mac, 128, os.path.join(icons, "128x128.png"))
    png32(mac, 64, os.path.join(icons, "64x64.png"))
    iconset = os.path.join(work, "icon.iconset")
    os.makedirs(iconset, exist_ok=True)
    for base, sizes in ((16, (16, 32)), (32, (32, 64)), (128, (128, 256)), (256, (256, 512)), (512, (512, 1024))):
        png32(mac, sizes[0], os.path.join(iconset, f"icon_{base}x{base}.png"))
        png32(mac, sizes[1], os.path.join(iconset, f"icon_{base}x{base}@2x.png"))
    run(["iconutil", "-c", "icns", iconset, "-o", os.path.join(icons, "icon.icns")])

    # 꽉 찬 판(Windows 등)
    full, _ = shaped(src, TILE, 1024, work, "full1024")
    small, _ = shaped(src, TILE_SMALL, 1024, work, "small1024")
    def full_png(size, out):
        if size <= 48:
            png32(small, size, out, sharpen=size <= 32)
        else:
            png32(full, size, out)
    ico_parts = []
    for s in (16, 24, 32, 48, 64, 128, 256):
        p = os.path.join(work, f"ico_{s}.png")
        full_png(s, p)
        ico_parts.append(p)
    write_ico(ico_parts, os.path.join(icons, "icon.ico"))
    full_png(32, os.path.join(icons, "32x32.png"))
    for s in (30, 44, 71, 89, 107, 142, 150, 284, 310):
        full_png(s, os.path.join(icons, f"Square{s}x{s}Logo.png"))
    full_png(50, os.path.join(icons, "StoreLogo.png"))

    # 트레이
    sil = silhouette(src, work)
    tb = template_base(sil, work)
    mac_outs = mac_tray(tb, work)
    shutil.copyfile(mac_outs["idle"], os.path.join(icons, "tray.png"))
    for k in ("working", "needs-reply", "offline"):
        shutil.copyfile(mac_outs[k], os.path.join(tray_dir, f"tray-mac-{k}@2x.png"))
    cb = os.path.join(work, "color_base_32.png")
    png32(small, 32, cb, sharpen=True)
    col = color_tray(cb, work)
    for k, p in col.items():
        shutil.copyfile(p, os.path.join(tray_dir, f"tray-win-{k}-32.png"))
    if args.keep_work:
        print("작업 폴더:", work)
    else:
        shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    main()
