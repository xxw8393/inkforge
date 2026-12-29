#!/usr/bin/env python3
"""从 Google Quick, Draw! 原始笔迹里按固定规则抽取真人样本，生成 examples/human/quickdraw.json。

数据：Google, Inc.，CC BY 4.0，https://github.com/googlecreativelab/quickdraw-dataset
规则：每类只取文件开头的一段，保留游戏识别成功（recognized）的记录，按原顺序跳过 SKIP 条后取 N 条。
坐标不变，只换成紧凑格式。
用法：fetch_human_strokes.py [--skip 0] [--n 15] [--out 路径] [--cache 目录]
"""
import argparse, json, os, urllib.request

MAP = {"line": ["line"], "circle": ["circle", "ellipse"], "triangle": ["triangle"],
       "square": ["rect"], "hexagon": ["polygon"]}
URL = "https://storage.googleapis.com/quickdraw_dataset/full/raw/{}.ndjson"
BUDGET = 1500000


def head(word, cache):
    p = cache and os.path.join(cache, word + ".ndjson")
    if p and os.path.exists(p):
        data = open(p, "rb").read()
    else:
        req = urllib.request.Request(URL.format(word), headers={"Range": f"bytes=0-{BUDGET}"})
        data = urllib.request.urlopen(req, timeout=60).read()
    return [json.loads(l) for l in data.decode().splitlines()[:-1]]


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--skip", type=int, default=0)
    ap.add_argument("--n", type=int, default=15)
    ap.add_argument("--cache")
    ap.add_argument("--out", default=os.path.join(os.path.dirname(__file__), "..", "examples", "human", "quickdraw.json"))
    a = ap.parse_args()
    rows = []
    for word, want in MAP.items():
        recs = [r for r in head(word, a.cache) if r["recognized"]][a.skip:a.skip + a.n]
        assert len(recs) == a.n, word
        for r in recs:
            rows.append(json.dumps({"key": r["key_id"], "word": word, "want": want, "drawing": r["drawing"]},
                                   separators=(",", ":")))
    meta = {"source": "Google, Inc. Quick, Draw! raw moderated dataset", "license": "CC BY 4.0 https://creativecommons.org/licenses/by/4.0/",
            "note": "每条笔画为 [[x..],[y..],[t..]]；want 是可接受的识别结果"}
    os.makedirs(os.path.dirname(a.out), exist_ok=True)
    with open(a.out, "w") as f:
        f.write(json.dumps(meta, ensure_ascii=False)[:-1] + ', "samples":[\n' + ",\n".join(rows) + "\n]}\n")


if __name__ == "__main__":
    main()
