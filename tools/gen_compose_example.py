#!/usr/bin/env python3
"""生成 examples/test-compose-scene.jsonl：只声明部件与关系、不写几何坐标的插画场景会话。

角色、道具、远景都用语义模板（默认调色板自带明暗与接触投影），位置与尺寸全部由关系求解。
唯一的数值是比例与间距；渐变的 from/to 属于上色参数，不是几何。

用法：python3 tools/gen_compose_example.py > examples/test-compose-scene.jsonl
"""
import json

COMMON = {"origin": "model_guess", "confidence": 0.85, "locked": True}


def frac(a, prop, k, b_prop=None, c=0):
    """a.prop = k × canvas.b_prop + c"""
    return {"rel": "ratio", "a": a, "prop": prop, "b": "canvas", "b_prop": b_prop or prop, "k": k, "c": c}


batches = [
    [
        {"op": "viewport", "bbox": [0, 0, 960, 640]},
        {"op": "layer", "action": "hide", "name": "default"},
        {"op": "layer", "action": "add", "name": "天空", "role": "background"},
        {"op": "layer", "action": "add", "name": "远景", "role": "background"},
        {"op": "layer", "action": "add", "name": "主体", "role": "foreground"},
        {"op": "layer", "action": "add", "name": "标注", "role": "annotation"},
        dict(COMMON, op="compose", layer="天空", explanation="天空与远景", parts=[
            {"name": "天空", "shape": "rect", "z_order": -30,
             "paint": {"gradient": {"type": "linear", "from": [0, 0], "to": [0, 480],
                                    "stops": [[0, "#8ec5ee"], [0.62, "#f7e1bd"], [1, "#f4c88e"]]}, "width": 0}},
            {"name": "太阳", "shape": "motif", "label": "太阳", "z_order": -25},
            {"name": "云甲", "shape": "motif", "label": "云", "w": 150, "h": 58, "z_order": -24},
            {"name": "云乙", "shape": "motif", "label": "云", "w": 110, "h": 42, "z_order": -24},
            {"name": "远山", "shape": "motif", "label": "群山", "layer": "远景", "z_order": -20,
             "paint": {"fill": "#93a6c0", "stroke": "#5d6f88"}},
            {"name": "近山", "shape": "motif", "label": "大山", "layer": "远景", "z_order": -18,
             "paint": {"fill": "#7d8fa9", "stroke": "#4f6079"}},
            {"name": "地面", "shape": "rect", "layer": "远景", "z_order": -10,
             "paint": {"gradient": {"type": "linear", "from": [0, 440], "to": [0, 640],
                                    "stops": [[0, "#ecca8e"], [1, "#d39a5c"]]}, "width": 0}},
            {"name": "沙丘", "shape": "ellipse", "layer": "远景", "z_order": -9,
             "paint": {"fill": "#f6dcaa", "fill_opacity": 0.55, "width": 0}},
        ], relations=[
            {"rel": "same", "items": ["天空", "canvas"], "prop": "size"},
            {"rel": "center_in", "a": "天空", "b": "canvas"},
            frac("太阳", "h", 0.17, "h"), frac("太阳", "cx", 0.80, "w"), frac("太阳", "top", 0.05, "h"),
            frac("云甲", "left", 0.08, "w"), frac("云甲", "top", 0.10, "h"),
            {"rel": "right_of", "a": "云乙", "b": "云甲", "gap": 140},
            {"rel": "align", "items": ["云甲", "云乙"], "edge": "cy"},
            {"rel": "align", "items": ["地面", "canvas"], "edge": "left"},
            {"rel": "align", "items": ["地面", "canvas"], "edge": "bottom"},
            {"rel": "same", "items": ["地面", "canvas"], "prop": "w"},
            frac("地面", "top", 0.70, "h"),
            {"rel": "on", "a": "远山", "b": "地面"}, {"rel": "on", "a": "近山", "b": "地面"},
            {"rel": "align", "items": ["远山", "canvas"], "edge": "left"},
            frac("远山", "w", 0.62, "w"), frac("远山", "h", 0.34, "h"),
            {"rel": "align", "items": ["近山", "canvas"], "edge": "right"},
            frac("近山", "w", 0.52, "w"), frac("近山", "h", 0.26, "h"),
            {"rel": "inside", "a": "沙丘", "b": "地面"},
            frac("沙丘", "w", 0.70, "w"), {"rel": "set", "a": "沙丘", "prop": "h", "value": 56},
            frac("沙丘", "left", 0.04, "w"), {"rel": "align", "items": ["沙丘", "地面"], "edge": "top"},
        ]),
    ],
    [
        dict(COMMON, op="compose", layer="主体", explanation="山洞与道具", parts=[
            {"name": "山洞", "shape": "motif", "label": "山洞", "aspect": 1.18},
            {"name": "宝箱", "shape": "motif", "label": "宝箱", "z_order": 2},
            {"name": "棕榈", "shape": "motif", "label": "棕榈", "z_order": 1},
            {"name": "岩石", "shape": "motif", "label": "岩石", "w": 84, "h": 54, "z_order": 3},
            {"name": "灌木", "shape": "motif", "label": "灌木", "w": 96, "h": 46, "z_order": 3},
        ], relations=[
            frac("山洞", "bottom", 0.80, "h"), frac("山洞", "h", 0.50, "h"),
            frac("山洞", "right", 1.0, "w", -48),
            {"rel": "attach", "a": "宝箱", "a_at": [0.5, 1], "b": "山洞", "b_at": [0.5, 1]},
            {"rel": "ratio", "a": "宝箱", "prop": "h", "b": "山洞", "k": 0.26},
            frac("棕榈", "h", 0.52, "h"), frac("棕榈", "left", 0.02, "w"), frac("棕榈", "bottom", 0.84, "h"),
            {"rel": "attach", "a": "岩石", "a_at": [0.7, 1], "b": "山洞", "b_at": [0.0, 1], "offset": [0, 6]},
            {"rel": "attach", "a": "灌木", "a_at": [0.3, 1], "b": "棕榈", "b_at": [0.5, 1], "offset": [0, 4]},
        ]),
    ],
    [
        dict(COMMON, op="compose", layer="主体", explanation="角色", parts=[
            {"name": "毛驴", "shape": "motif", "label": "毛驴", "z_order": 4},
            {"name": "阿里巴巴", "shape": "motif", "label": "阿里巴巴", "z_order": 5},
        ], relations=[
            frac("毛驴", "bottom", 0.93, "h"), frac("阿里巴巴", "bottom", 0.93, "h"),
            {"rel": "ratio", "a": "毛驴", "prop": "h", "b": "山洞", "k": 0.70},
            {"rel": "ratio", "a": "阿里巴巴", "prop": "h", "b": "毛驴", "k": 1.12},
            {"rel": "left_of", "a": "阿里巴巴", "b": "毛驴", "gap": -6},
            {"rel": "left_of", "a": "毛驴", "b": "山洞", "gap": 8},
            {"rel": "front", "a": "阿里巴巴", "b": "毛驴"},
        ]),
    ],
    [
        dict(COMMON, op="compose", layer="标注", explanation="标题牌匾", parts=[
            {"name": "牌匾", "shape": "rect", "paint": {"fill": "#5b2410", "stroke": "#e2b04a", "width": 2.5, "shadow": 4}},
            {"name": "标题", "shape": "text", "content": "芝麻开门", "h": 30, "z_order": 2,
             "paint": {"fill": "#fde7b0", "width": 0}},
        ], relations=[
            {"rel": "ratio", "a": "牌匾", "prop": "w", "b": "标题", "k": 1, "c": 56},
            {"rel": "ratio", "a": "牌匾", "prop": "h", "b": "标题", "k": 1, "c": 26},
            {"rel": "center_in", "a": "标题", "b": "牌匾"},
            {"rel": "center_in", "a": "牌匾", "b": "canvas", "axis": "x"},
            frac("牌匾", "top", 0.05, "h"),
        ]),
    ],
]


def call(i, name, args):
    return {"jsonrpc": "2.0", "id": i, "method": "tools/call", "params": {"name": name, "arguments": args}}


lines = [{"jsonrpc": "2.0", "id": 1, "method": "initialize"}]
for rev, cmds in enumerate(batches):
    batch = {"request_id": f"compose-scene-{rev}", "revision": rev, "commands": cmds}
    lines.append(call(len(lines) + 1, "inkforge_apply", {"batch": json.dumps(batch, ensure_ascii=False)}))
lines.append(call(len(lines) + 1, "inkforge_inspect", {}))
lines.append(call(len(lines) + 1, "inkforge_effect", {"name": "effect-compose-scene", "width": 960, "height": 640}))
lines.append(call(len(lines) + 1, "inkforge_verify", {"width": 480, "height": 320}))
for line in lines:
    print(json.dumps(line, ensure_ascii=False))
