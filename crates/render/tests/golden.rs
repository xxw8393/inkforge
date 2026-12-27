//! golden: 黄金回归测试（需 `--features resvg`）。
//! 锁死四路一致闭环：DisplayList IR 反查 / tiny-skia vs resvg < 0.005 / DXF / Hard Gates / override_slot。

#![cfg(feature = "resvg")]

use commands::{Batch, Executor};
use evidence::Viewport;
use exporters::ir::{self, Theme};
use ink_core::{Document, RenderPurpose};
use render::resvg::verify_roundtrip;
use render::RenderOptions;

#[test]
fn golden_cubic_paint_blend_clip_shadow_and_override_slot() {
    let mut d = Document::new();
    let ex = Executor { actor: "golden".into() };
    let batch = Batch::from_json(r##"{
        "request_id": "golden-1",
        "revision": 0,
        "commands": [
            {"op": "viewport", "bbox": [0, 0, 640, 400]},
            {"op": "layer", "action": "add", "name": "seed", "role": "seed"},
            {"op": "layer", "action": "add", "name": "bg", "role": "background"},
            {"op": "layer", "action": "add", "name": "main", "role": "foreground"},
            {"op": "layer", "action": "add", "name": "annot", "role": "annotation"},
            {"op": "add_object", "shape": "rect", "corners": [[40,40],[240,40],[240,200],[40,200]], "layer": "seed", "origin": "geometric"},
            {"op": "add_object", "shape": "rect", "corners": [[0,0],[640,0],[640,400],[0,400]], "layer": "bg",
             "paint": {"gradient": {"type": "linear", "from": [0,0], "to": [0,400], "stops": [[0,"#eff6ff"],[1,"#fefce8"]]}, "stroke_width": 0}},
            {"op": "add_object", "shape": "semantic_instance", "label": "船体/舷弧", "bbox": {"min_x": 80, "min_y": 110, "max_x": 420, "max_y": 290}, "layer": "main", "origin": "user_specified", "locked": false},
            {"op": "object", "id": 3, "action": "override_slot", "slot": "sheer_curve",
             "patch": {"shape": "cubic_path", "d": "M 86 146 C 170 96 330 96 414 146", "closed": false}},
            {"op": "add_object", "shape": "cubic_path", "d": "M 460 220 C 490 150 560 150 590 220 Z", "closed": true, "layer": "main",
             "paint": {"gradient": {"type": "radial", "c": [525,190], "r": 70, "stops": [[0,"#fde68a"],[1,"#b45309"]]}, "stroke": "#7c2d12", "stroke_width": 2.0, "shadow": 6.0, "composite": "multiply", "clip": [450, 140, 600, 240]}},
            {"op": "add_object", "shape": "text", "content": "黄金回归：IR 全通道闭环", "x": 32, "y": 42, "size": 20, "layer": "annot", "origin": "user_specified"}
        ]
    }"##).unwrap();
    ex.apply(&mut d, &batch).unwrap();

    // 1. Seed 层永不泄漏进 Delivery DisplayList
    let ops = ir::build_display_list(&d, Theme::Delivery, RenderPurpose::Delivery, true);
    assert!(ops.iter().all(|o| o.layer != "seed"), "seed 层不得泄漏进交付 IR");
    assert!(ir::verify_traceability(&ops).is_ok());

    // 2. override_slot 真的替换了 sheer_curve 为指定 cubic_path（未叠画）
    let overridden = ops.iter()
        .filter(|o| o.id == 3 && matches!(&o.shape, ir::IrShape::Cubic { d, .. } if d == "M 86 146 C 170 96 330 96 414 146"))
        .count();
    assert_eq!(overridden, 1, "sheer_curve 槽位应被精确替换为目标 CubicPath");

    // 3. 四路闭环像素差 < 0.005 且 Hard Gates 全过
    let vp = Viewport::of(&d, 20.0);
    let rep = verify_roundtrip(&d, vp, &RenderOptions { width: 640, height: 400, ..RenderOptions::default() }).unwrap();
    assert!(rep.dxf_lines > 20);
    assert!(rep.mismatch_ratio < 0.005, "mismatch_ratio 过大: {:?}", rep);
    assert!(rep.gates.all_pass, "Hard Gates 未过: {:?}", rep.gates);
    assert!(rep.consistent, "未通过闭环: {:?}", rep);
}
