"""Écrit l'icône PNG (192 px) sans dépendance : une route qui serpente."""
import math, struct, sys, zlib

N, S = 192, 3
SKY, HILL, ROAD, LINE = (232, 150, 92), (58, 84, 66), (44, 47, 54), (240, 236, 226)

def color(x, y):
    if y < 0.42 + 0.05 * math.sin(7 * x + 1):
        return SKY
    t = max(0.0, (y - 0.42) / 0.58)
    d = abs(x - (0.5 + 0.2 * math.sin(1.2 + 6.5 * (1 - t) ** 1.6) * (0.35 + 0.65 * t)))
    half = 0.02 + 0.2 * t * t
    if d < half * 0.07 and int(9 * t ** 0.6) % 2 == 0:
        return LINE
    return ROAD if d < half else HILL

rows = b""
for j in range(N):
    rows += b"\0"
    for i in range(N):
        s = [color((i + (a + 0.5) / S) / N, (j + (b + 0.5) / S) / N) for a in range(S) for b in range(S)]
        rows += bytes(sum(c[k] for c in s) // len(s) for k in range(3))

def chunk(kind, data):
    return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

with open(sys.argv[1], "wb") as f:
    f.write(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", N, N, 8, 2, 0, 0, 0)))
    f.write(chunk(b"IDAT", zlib.compress(rows, 9)) + chunk(b"IEND", b""))
