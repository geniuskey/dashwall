"""DashWall 아이콘 생성기 (외부 라이브러리 없이 표준 라이브러리만 사용)

    python3 assets/make_icon.py

assets/dashwall.ico (16~256px) 와 미리보기 assets/dashwall-preview.png 를 만든다.
모양: 모니터 화면 안의 막대 차트 = "대시보드를 띄운 바탕화면".
"""

import os
import struct
import zlib

HERE = os.path.dirname(os.path.abspath(__file__))
SIZES = [16, 20, 24, 32, 40, 48, 64, 256]
SS = 4  # 슈퍼샘플링 (안티에일리어싱)


def hex_rgb(h):
    return tuple(int(h[i:i + 2], 16) for i in (1, 3, 5))


BODY = hex_rgb("#46596E")
SCREEN_TOP = hex_rgb("#3AA0FF")
SCREEN_BOTTOM = hex_rgb("#0B5CC4")
BAR = (255, 255, 255)
ACCENT = hex_rgb("#FFC83D")


def in_round_rect(x, y, l, t, r, b, rad):
    if x < l or x > r or y < t or y > b:
        return False
    cx = min(max(x, l + rad), r - rad)
    cy = min(max(y, t + rad), b - rad)
    return (x - cx) ** 2 + (y - cy) ** 2 <= rad * rad


def layout(size):
    """작은 크기에서도 형태가 뭉개지지 않도록 크기별로 비율을 조금 다르게"""
    small = size <= 24
    return {
        "body": (0.03, 0.10, 0.97, 0.78, 0.10 if not small else 0.08),
        "screen": (0.10, 0.17, 0.90, 0.71, 0.04),
        "neck": (0.42, 0.78, 0.58, 0.88),
        "base": (0.24, 0.86, 0.76, 0.95, 0.04),
        # 막대: (left, right, top) — bottom 은 화면 아래 여백 위
        "bars": [(0.20, 0.33, 0.48), (0.40, 0.53, 0.34), (0.60, 0.73, 0.25)] if small
        else [(0.18, 0.29, 0.50), (0.34, 0.45, 0.38), (0.50, 0.61, 0.44), (0.66, 0.77, 0.27)],
        "bar_bottom": 0.63,
        "dot": None if small else (0.835, 0.25, 0.035),
    }


def color_at(x, y, L):
    """(x, y) 정규화 좌표의 RGBA. 뒤에 그린 것이 위."""
    l, t, r, b, rad = L["body"]
    if in_round_rect(x, y, l, t, r, b, rad):
        c = BODY + (255,)
    else:
        c = None
    nl, nt, nr, nb = L["neck"]
    if nl <= x <= nr and nt <= y <= nb:
        c = BODY + (255,)
    bl, bt, br, bb, brad = L["base"]
    if in_round_rect(x, y, bl, bt, br, bb, brad):
        c = BODY + (255,)

    sl, st, sr, sb, srad = L["screen"]
    if in_round_rect(x, y, sl, st, sr, sb, srad):
        k = (y - st) / (sb - st)
        c = tuple(round(SCREEN_TOP[i] + (SCREEN_BOTTOM[i] - SCREEN_TOP[i]) * k) for i in range(3)) + (255,)
        for bl_, br_, bt_ in L["bars"]:
            if bl_ <= x <= br_ and bt_ <= y <= L["bar_bottom"]:
                c = BAR + (255,)
        if L["dot"]:
            dx, dy, dr = L["dot"]
            if (x - dx) ** 2 + (y - dy) ** 2 <= dr * dr:
                c = ACCENT + (255,)
    return c


def render(size):
    L = layout(size)
    px = []
    for py in range(size):
        row = []
        for px_ in range(size):
            acc = [0.0, 0.0, 0.0, 0.0]
            for sy in range(SS):
                for sx in range(SS):
                    x = (px_ + (sx + 0.5) / SS) / size
                    y = (py + (sy + 0.5) / SS) / size
                    c = color_at(x, y, L)
                    if c:
                        a = c[3] / 255
                        acc[0] += c[0] * a
                        acc[1] += c[1] * a
                        acc[2] += c[2] * a
                        acc[3] += a
            n = SS * SS
            a = acc[3] / n
            if a > 0:
                row.append((round(acc[0] / acc[3]), round(acc[1] / acc[3]), round(acc[2] / acc[3]), round(a * 255)))
            else:
                row.append((0, 0, 0, 0))
        px.append(row)
    return px


def png_bytes(px):
    h, w = len(px), len(px[0])
    raw = b"".join(b"\x00" + bytes(v for p in row for v in p) for row in px)

    def chunk(tag, data):
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)

    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 6, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b""))


def dib_bytes(px):
    """ICO 안의 32bpp BMP (BITMAPINFOHEADER + BGRA bottom-up + AND 마스크)"""
    h, w = len(px), len(px[0])
    header = struct.pack("<IiiHHIIiiII", 40, w, h * 2, 1, 32, 0, 0, 0, 0, 0, 0)
    xor = b"".join(bytes((p[2], p[1], p[0], p[3])) for row in reversed(px) for p in row)
    mask_stride = ((w + 31) // 32) * 4
    mask = bytearray()
    for row in reversed(px):
        bits = bytearray(mask_stride)
        for x, p in enumerate(row):
            if p[3] == 0:
                bits[x // 8] |= 0x80 >> (x % 8)
        mask += bits
    return header + xor + bytes(mask)


def main():
    images = []
    for s in SIZES:
        px = render(s)
        data = png_bytes(px) if s >= 256 else dib_bytes(px)
        images.append((s, data, px))

    out = struct.pack("<HHH", 0, 1, len(images))
    offset = 6 + 16 * len(images)
    for s, data, _ in images:
        out += struct.pack("<BBBBHHII", s % 256, s % 256, 0, 0, 1, 32, len(data), offset)
        offset += len(data)
    out += b"".join(d for _, d, _ in images)
    with open(os.path.join(HERE, "dashwall.ico"), "wb") as f:
        f.write(out)

    # 미리보기: 각 크기를 가로로 나란히 (밝은 배경 / 어두운 배경)
    gap = 12
    total_w = sum(s for s, _, _ in images) + gap * (len(images) + 1)
    total_h = (256 + gap * 2) * 2
    canvas = []
    for y in range(total_h):
        bg = (243, 243, 243) if y < total_h // 2 else (32, 32, 32)
        canvas.append([bg + (255,)] * total_w)
    for half in range(2):
        x0 = gap
        for s, _, px in images:
            y0 = half * (total_h // 2) + gap + (256 - s)
            for y in range(s):
                for x in range(s):
                    r, g, b, a = px[y][x]
                    br, bg_, bb, _ = canvas[y0 + y][x0 + x]
                    k = a / 255
                    canvas[y0 + y][x0 + x] = (round(r * k + br * (1 - k)), round(g * k + bg_ * (1 - k)),
                                              round(b * k + bb * (1 - k)), 255)
            x0 += s + gap
    with open(os.path.join(HERE, "dashwall-preview.png"), "wb") as f:
        f.write(png_bytes(canvas))


if __name__ == "__main__":
    main()
