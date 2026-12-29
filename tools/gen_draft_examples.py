#!/usr/bin/env python3
"""生成 examples/draft/ 下的三份合成草图（可重复）。"""
import json, math, os, random

OUT = os.path.join(os.path.dirname(__file__), "..", "examples", "draft")
rng = random.Random(7)


def seg(*v, n=30):
    o = [(a[0] + (b[0] - a[0]) * i / n, a[1] + (b[1] - a[1]) * i / n) for a, b in zip(v, v[1:]) for i in range(n)]
    return o + [v[-1]]


def loop(*v, start=0.1, span=1.03):
    d = seg(*v, v[0])[:-1]
    m = len(d)
    return [d[(int(start * m) + i) % m] for i in range(int(span * m) + 1)]


def rect(x, y, w, h):
    return loop((x, y), (x + w, y), (x + w, y + h), (x, y + h))


def ell(cx, cy, a, b=None):
    b = b or a
    return [(cx + a * math.cos(t), cy + b * math.sin(t)) for t in (0.4 + 2 * math.pi * 1.03 * i / 100 for i in range(101))]


def smooth(*v, n=14):
    p = [v[0], *v, v[-1]]
    o = []
    for i in range(1, len(p) - 2):
        for k in range(n):
            t = k / n
            o.append(tuple(0.5 * (2 * p[i][c] + (p[i + 1][c] - p[i - 1][c]) * t + (2 * p[i - 1][c] - 5 * p[i][c] + 4 * p[i + 1][c] - p[i + 2][c]) * t * t
                                  + (3 * p[i][c] - p[i - 1][c] - 3 * p[i + 1][c] + p[i + 2][c]) * t ** 3) for c in (0, 1)))
    return o + [v[-1]]


def shake(v, amp):
    p1, p2, f = rng.uniform(0, 6), rng.uniform(0, 6), rng.uniform(1.5, 3)
    return [(x + amp * math.sin(f * i / len(v) * 6.28 + p1), y + amp * math.cos(1.3 * f * i / len(v) * 6.28 + p2)) for i, (x, y) in enumerate(v)]


def figure(x, top, foot):
    """火柴人：头、身、臂、腿"""
    s = foot - top
    r = s * 0.1
    return [shake(v, 1.0) for v in (ell(x, top + r, r), seg((x, top + 2 * r), (x, top + 0.62 * s)),
            seg((x - 0.2 * s, top + 0.36 * s), (x + 0.2 * s, top + 0.36 * s)),
            seg((x - 0.13 * s, foot), (x, top + 0.62 * s), (x + 0.13 * s, foot)))]


def beast(x, y, w, h):
    """四足：身子、头、腿"""
    body = ell(x + w * 0.42, y + h * 0.45, w * 0.36, h * 0.2)
    head = [seg((x + w * 0.72, y + h * 0.36), (x + w * 0.86, y + h * 0.14)), ell(x + w * 0.9, y + h * 0.16, w * 0.1, h * 0.1)]
    legs = [seg((x + w * k, y + h * 0.6), (x + w * k, y + h)) for k in (0.2, 0.62)]
    return [shake(v, 1.0) for v in [body, *head, *legs]]


def write(name, groups, amp=1.5):
    t, sid, out = 0, 0, []
    for g in groups:
        for v in g:
            sid += 1
            pts = [{"x": round(x, 1), "y": round(y, 1), "t": t + i * 6, "pressure": 0.5} for i, (x, y) in enumerate(shake(v, amp))]
            out.append(json.dumps({"id": sid, "tool": "pen", "points": pts}, separators=(",", ":")))
            t += len(v) * 6 + 300
        t += 2500
    with open(os.path.join(OUT, name + ".ink.json"), "w") as f:
        f.write('{"viewport":[0,0,1000,600],"strokes":[\n' + ",\n".join(out) + "\n]}\n")


write("meadow", [
    [seg((20, 503), (980, 497), n=80)],
    figure(150, 270, 498),
    beast(270, 300, 220, 198),
    [smooth((590, 496), (650, 380), (700, 300), (745, 330), (790, 210), (840, 150), (890, 280), (950, 496))],
])
write("plate", [[
    rect(200, 150, 600, 300),
    ell(330, 300, 48), ell(670, 306, 51), ell(500, 290, 26),
    rect(270, 395, 90, 25),
]], amp=2.0)
write("platform", [
    [rect(180, 400, 640, 110)],
    [ell(260, 455, 24)],
    [ell(740, 459, 25)],
    figure(400, 170, 396),
    [rect(540, 310, 120, 88)],
])
