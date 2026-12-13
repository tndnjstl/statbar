#!/usr/bin/env python3
"""res/statbar.ico 만들기 (외부 라이브러리 없이): 둥근 사각형 위 막대 3개(파랑·파랑·주황).
크기 16·20·24·32·40·48·64·256, 각 크기는 PNG 로 넣는다 (윈도우 비스타 이후 지원)."""
import struct, zlib, os, sys

def rrect(x, y, x0, y0, x1, y1, r):
    """점이 둥근 사각형 안이면 True"""
    if x < x0 or x > x1 or y < y0 or y > y1:
        return False
    cx = min(max(x, x0 + r), x1 - r)
    cy = min(max(y, y0 + r), y1 - r)
    return (x - cx) ** 2 + (y - cy) ** 2 <= r * r

def render(n):
    ss = 4  # 슈퍼샘플링
    bg = (32, 36, 44)
    bars = [(0.22, 0.55, (74, 163, 255)), (0.43, 0.75, (74, 163, 255)), (0.64, 0.38, (255, 159, 10))]
    px = []
    for j in range(n):
        row = []
        for i in range(n):
            acc = [0.0, 0.0, 0.0, 0.0]
            for sj in range(ss):
                for si in range(ss):
                    u = (i + (si + 0.5) / ss) / n
                    v = (j + (sj + 0.5) / ss) / n
                    col = None
                    if rrect(u, v, 0.04, 0.04, 0.96, 0.96, 0.2):
                        col = bg
                        for (bx, h, c) in bars:
                            if rrect(u, v, bx, 0.8 - h * 0.62, bx + 0.14, 0.8, 0.03):
                                col = c
                    if col:
                        acc[0] += col[0]; acc[1] += col[1]; acc[2] += col[2]; acc[3] += 1
            a = acc[3] / (ss * ss)
            if acc[3]:
                row.append((int(acc[0] / acc[3]), int(acc[1] / acc[3]), int(acc[2] / acc[3]), int(a * 255 + 0.5)))
            else:
                row.append((0, 0, 0, 0))
        px.append(row)
    return px

def png(n, px):
    raw = b"".join(b"\x00" + b"".join(struct.pack("BBBB", *p) for p in row) for row in px)
    def chunk(t, d):
        return struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d) & 0xFFFFFFFF)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", n, n, 8, 6, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b"")

def main(out):
    sizes = [16, 20, 24, 32, 40, 48, 64, 256]
    imgs = [png(n, render(n)) for n in sizes]
    head = struct.pack("<HHH", 0, 1, len(sizes))
    off = 6 + 16 * len(sizes)
    dirs = b""
    for n, d in zip(sizes, imgs):
        dirs += struct.pack("<BBBBHHII", n % 256, n % 256, 0, 0, 1, 32, len(d), off)
        off += len(d)
    with open(out, "wb") as f:
        f.write(head + dirs + b"".join(imgs))
    print(out, os.path.getsize(out), "bytes")

if __name__ == "__main__":
    main(sys.argv[1] if len(sys.argv) > 1 else os.path.join(os.path.dirname(__file__), "..", "res", "statbar.ico"))
