//! 参考图矢量化往返：模板渲染成图 → 矢量化成新模板 → 再渲染，剪影与颜色都要贴近原图。

#![cfg(feature = "skia")]

use commands::{Batch, Executor};
use evidence::Viewport;
use exporters::ir::{self, Theme};
use ink_core::{Document, RenderPurpose};
use motifs::trace::{trace, TraceOptions};
use render::RenderOptions;

const W: u32 = 320;

fn render_label(label: &str, f: [f64; 4]) -> Vec<u8> {
    let mut d = Document::new();
    let b = Batch::from_json(&format!(r#"{{"request_id":"t","revision":0,"commands":[
        {{"op":"viewport","bbox":[0,0,320,320]}},
        {{"op":"add_object","shape":"semantic_instance","label":"{}","bbox":{{"min_x":{},"min_y":{},"max_x":{},"max_y":{}}},"layer":"default"}}]}}"#,
        label, f[0], f[1], f[2], f[3])).unwrap();
    Executor { actor: "t".into() }.apply(&mut d, &b).unwrap();
    let ops = ir::build_display_list(&d, Theme::Delivery, RenderPurpose::Delivery, false);
    let vp = Viewport { min_x: 0.0, min_y: 0.0, max_x: 320.0, max_y: 320.0 };
    render::skia::render_ir_rgba(&ops, vp, &RenderOptions { width: W, height: W, background: [255, 255, 255], ..Default::default() }).unwrap()
}

#[test]
fn traced_donkey_reproduces_silhouette_and_colors() {
    let src = render_label("毛驴", [20.0, 20.0, 300.0, 300.0]);
    let def = trace(&src, W, W, "矢量化测试驴", &TraceOptions { colors: 6, shadow: false, ..Default::default() }).unwrap();
    motifs::register(def).unwrap();
    let ink = |p: &[u8]| p[0] < 235 || p[1] < 235 || p[2] < 235;
    // 矢量化模板按自身内容盒归一化：把它放到原图内容盒上再比
    let (mut x0, mut y0, mut x1, mut y1) = (W, W, 0, 0);
    for (i, p) in src.chunks(4).enumerate() {
        let (x, y) = (i as u32 % W, i as u32 / W);
        if ink(p) { x0 = x0.min(x); y0 = y0.min(y); x1 = x1.max(x + 1); y1 = y1.max(y + 1); }
    }
    let (bw, bh) = ((x1 - x0) as f64, (y1 - y0) as f64);
    let side = bw.max(bh);
    let fx = x0 as f64 - (side - bw) / 2.0;
    let out = render_label("矢量化测试驴", [fx, y1 as f64 - side, fx + side, y1 as f64]);
    if let Ok(dir) = std::env::var("INKFORGE_TRACE_DUMP") {
        for (name, img) in [("trace-src", &src), ("trace-out", &out)] {
            let pm = tiny_skia_png(img);
            std::fs::write(format!("{}/{}.png", dir, name), pm).unwrap();
        }
    }
    let (mut inter, mut union, mut err, mut n) = (0usize, 0usize, 0.0f64, 0usize);
    for (a, b) in src.chunks(4).zip(out.chunks(4)) {
        let (ia, ib) = (ink(a), ink(b));
        if ia || ib { union += 1; }
        if ia && ib {
            inter += 1;
            err += (0..3).map(|k| (a[k] as f64 - b[k] as f64).abs()).sum::<f64>() / 3.0;
            n += 1;
        }
    }
    let iou = inter as f64 / union.max(1) as f64;
    let mean_err = err / n.max(1) as f64;
    eprintln!("剪影 IoU {:.3}，平均颜色误差 {:.1}", iou, mean_err);
    assert!(iou > 0.9, "剪影 IoU {:.3}", iou);
    assert!(mean_err < 30.0, "平均颜色误差 {:.1}", mean_err);
}

fn tiny_skia_png(rgba: &[u8]) -> Vec<u8> {
    let r = evidence::Raster { w: W as usize, h: W as usize, px: rgba.chunks(4).map(|p| [p[0], p[1], p[2]]).collect() };
    render::png::encode_rgb(&r)
}
