"""Generates assets/chronos.ico and docs/images/icon.png (no third-party packages needed)."""
import math, os, struct, zlib


def box(u, v, x0, y0, x1, y1, r, n):
    """Coverage of a rounded rectangle in the -1..1 square, antialiased for size n."""
    cx, cy, hw, hh = (x0 + x1) / 2, (y0 + y1) / 2, (x1 - x0) / 2, (y1 - y0) / 2
    qx, qy = abs(u - cx) - (hw - r), abs(v - cy) - (hh - r)
    d = math.hypot(max(qx, 0), max(qy, 0)) + min(max(qx, qy), 0) - r
    return min(max(-d * n / 2 + 0.5, 0), 1)


def pixel(x, y, n):
    u, v = (x + 0.5) / n * 2 - 1, (y + 0.5) / n * 2 - 1
    body = box(u, v, -0.94, -0.94, 0.94, 0.94, 0.42, n)
    # one flat blue, very slightly deeper towards the bottom
    t = (v + 1) / 2
    col = [47 - 8 * t, 111 - 16 * t, 222 - 24 * t]
    # three windows tiled on a screen: the thing the app does best
    gap = 0.07 if n >= 32 else 0.09
    panes = (
        ((-0.55, -0.52, -gap, 0.52), 1.0),
        ((gap, -0.52, 0.55, -gap), 1.0),
        ((gap, gap, 0.55, 0.52), 0.55),
    )
    for (x0, y0, x1, y1), strength in panes:
        m = box(u, v, x0, y0, x1, y1, 0.10, n) * strength
        col = [c + (255 - c) * m for c in col]
    return (int(col[0]), int(col[1]), int(col[2]), int(255 * body))


def png(n):
    raw = b"".join(b"\x00" + b"".join(bytes(pixel(x, y, n)) for x in range(n)) for y in range(n))

    def chunk(t, d):
        return struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d) & 0xFFFFFFFF)

    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", n, n, 8, 6, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b""))


root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
here = os.path.join(root, "assets")
sizes = [16, 20, 24, 32, 48, 64, 128, 256]
images = [png(s) for s in sizes]
off = 6 + 16 * len(sizes)
out = struct.pack("<HHH", 0, 1, len(sizes))
for s, img in zip(sizes, images):
    out += struct.pack("<BBBBHHII", s % 256, s % 256, 0, 0, 1, 32, len(img), off)
    off += len(img)
with open(os.path.join(here, "chronos.ico"), "wb") as f:
    f.write(out + b"".join(images))
docs = os.path.join(root, "docs", "images")
os.makedirs(docs, exist_ok=True)
with open(os.path.join(docs, "icon.png"), "wb") as f:
    f.write(images[-1])
print("wrote assets/chronos.ico and docs/images/icon.png")
