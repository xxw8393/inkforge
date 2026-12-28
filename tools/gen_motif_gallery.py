#!/usr/bin/env python3
"""生成语义模板总览：每个模板一格，默认调色板。

用法：
  python3 tools/gen_motif_gallery.py > examples/test-motif-gallery.jsonl
  python3 tools/gen_motif_gallery.py params > examples/test-motif-params.jsonl   # 朝向 / 姿态 / 细节参数
"""
import json
import sys

PARAMS = len(sys.argv) > 1 and sys.argv[1] == "params"
LABELS = ["阿里巴巴", "大盗", "毛驴", "四十大盗与油罐", "宝箱",
          "山洞", "大山", "树", "树林", "棕榈",
          "太阳", "云", "岩石", "灌木", "油罐"]
if PARAMS:
    LABELS = ["阿里巴巴", "阿里巴巴(pose=raise)", "毛驴", "毛驴(pose=walk)", "毛驴(facing=left, pose=walk)",
              "毛驴(detail=0)", "毛驴(detail=1)", "兔子(facing=left)", "乌龟(facing=left)", "大盗(detail=1)",
              "山洞(detail=0)", "山洞(detail=1)", "树林(detail=0)", "宝箱(detail=1)", "骆驼（无模板）"]
NAME = "effect-motif-params" if PARAMS else "effect-motif-gallery"
TITLE = "InkForge 模板参数：姿态 / 朝向 / 细节程度" if PARAMS else "InkForge 语义模板 v2 · 默认调色板"
COLS, CELL_W, CELL_H, TOP = 5, 192, 200, 40

cmds = [
    {"op": "viewport", "bbox": [0, 0, 960, 640]},
    {"op": "layer", "action": "hide", "name": "default"},
    {"op": "layer", "action": "add", "name": "底", "role": "background"},
    {"op": "layer", "action": "add", "name": "模板", "role": "foreground"},
    {"op": "layer", "action": "add", "name": "标注", "role": "annotation"},
    {"op": "add_object", "shape": "rect", "corners": [[0, 0], [960, 0], [960, 640], [0, 640]], "layer": "底",
     "paint": {"gradient": {"type": "linear", "from": [0, 0], "to": [0, 640],
                            "stops": [[0, "#f8f4ec"], [1, "#efe6d6"]]}, "width": 0}},
    {"op": "add_object", "shape": "text", "content": TITLE, "x": 24, "y": 28, "size": 18,
     "layer": "标注", "paint": {"fill": "#3b2f25"}},
]
for i, label in enumerate(LABELS):
    cx, cy = i % COLS, i // COLS
    x0, y0 = cx * CELL_W + 16, TOP + cy * CELL_H + 6
    cmds.append({"op": "add_object", "shape": "semantic_instance", "label": label, "layer": "模板",
                 "bbox": {"min_x": x0, "min_y": y0, "max_x": x0 + CELL_W - 32, "max_y": y0 + CELL_H - 40}})
    cmds.append({"op": "add_object", "shape": "text", "content": label, "x": x0 + 4, "y": y0 + CELL_H - 18,
                 "size": 13, "layer": "标注", "paint": {"fill": "#4a3b2e"}})


def call(i, name, args):
    return {"jsonrpc": "2.0", "id": i, "method": "tools/call", "params": {"name": name, "arguments": args}}


batch = {"request_id": NAME, "revision": 0, "commands": cmds}
lines = [{"jsonrpc": "2.0", "id": 1, "method": "initialize"},
         call(2, "inkforge_apply", {"batch": json.dumps(batch, ensure_ascii=False)}),
         call(3, "inkforge_effect", {"name": NAME, "width": 960, "height": 640}),
         call(4, "inkforge_verify", {"width": 960, "height": 640})]
for line in lines:
    print(json.dumps(line, ensure_ascii=False))
