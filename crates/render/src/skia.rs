//! skia 后端（--features skia）：完全消费 DisplayList IR（&[DisplayOp]）。
//! 支持：CubicPath（cubic_to）/ 实色 / LinearGradient / RadialGradient /
//! Pattern (hatch/dots) / StrokeDash / 每对象 Clip Mask / BlendMode / Drop Shadow。
//! 版本锁定 `=0.11.4`，与 resvg 0.45 内部同源。

use crate::{RenderOptions, RenderOutput, Renderer};
use evidence::Viewport;
use exporters::ir::{self, DisplayOp, IrShape, Theme};
use ink_core::{
    parse_css_color, parse_cubic_path, BBox, BlendMode, Document, Gradient, PathCmd, PatternKind,
    RenderPurpose,
};
use tiny_skia::*;

#[derive(Clone, Debug, Default)]
pub struct SkiaRenderer;

fn rgba_color(s: &str, alpha_mul: f32) -> Color {
    let [r, g, b, a] = parse_css_color(s).unwrap_or([51, 65, 85, 255]);
    let aa = ((a as f32 / 255.0) * alpha_mul.clamp(0.0, 1.0) * 255.0).round() as u8;
    Color::from_rgba8(r, g, b, aa)
}

fn map_blend(b: BlendMode) -> tiny_skia::BlendMode {
    match b {
        BlendMode::SourceOver => tiny_skia::BlendMode::SourceOver,
        BlendMode::Multiply => tiny_skia::BlendMode::Multiply,
        BlendMode::Screen => tiny_skia::BlendMode::Screen,
        BlendMode::Overlay => tiny_skia::BlendMode::Overlay,
    }
}

/// 等比 Fit（letterbox）：单一尺度 + 居中偏移，SVG 与 skia 两条路共用。
pub fn fit(vp: &Viewport, w: u32, h: u32) -> (f32, f32, f32) {
    let vw = (vp.max_x - vp.min_x).max(1e-6);
    let vh = (vp.max_y - vp.min_y).max(1e-6);
    let s = (w as f64 / vw).min(h as f64 / vh) as f32;
    let tx = (w as f32 - vw as f32 * s) / 2.0;
    let ty = (h as f32 - vh as f32 * s) / 2.0;
    (s, tx, ty)
}

fn map_pt(vp: &Viewport, s: f32, tx: f32, ty: f32, x: f64, y: f64) -> (f32, f32) {
    (tx + ((x - vp.min_x) as f32) * s, ty + ((y - vp.min_y) as f32) * s)
}

fn push_poly(pb: &mut PathBuilder, pts: &[(f64, f64)], vp: &Viewport, s: f32, tx: f32, ty: f32, close: bool) {
    if pts.is_empty() { return; }
    let (x, y) = map_pt(vp, s, tx, ty, pts[0].0, pts[0].1);
    pb.move_to(x, y);
    for &(px, py) in &pts[1..] {
        let (a, b) = map_pt(vp, s, tx, ty, px, py);
        pb.line_to(a, b);
    }
    if close { pb.close(); }
}

fn ellipse_pts(cx: f64, cy: f64, a: f64, b: f64, rot: f64) -> Vec<(f64, f64)> {
    let (co, si) = (rot.cos(), rot.sin());
    (0..128).map(|i| {
        let t = i as f64 / 128.0 * std::f64::consts::TAU;
        let (u, v) = (a * t.cos(), b * t.sin());
        (cx + u * co - v * si, cy + u * si + v * co)
    }).collect()
}

fn ir_shape_to_path(shape: &IrShape, vp: &Viewport, s: f32, tx: f32, ty: f32) -> Option<Path> {
    let mut pb = PathBuilder::new();
    match shape {
        IrShape::Line { from, to } => push_poly(&mut pb, &[*from, *to], vp, s, tx, ty, false),
        IrShape::Poly { points } => push_poly(&mut pb, points, vp, s, tx, ty, false),
        IrShape::Polygon { points } => push_poly(&mut pb, points, vp, s, tx, ty, true),
        IrShape::Ellipse { cx, cy, rx, ry, rot } => {
            push_poly(&mut pb, &ellipse_pts(*cx, *cy, *rx, *ry, *rot), vp, s, tx, ty, true);
        }
        IrShape::Cubic { d, closed } => {
            let cmds = parse_cubic_path(d);
            let mut has_close = false;
            for c in cmds {
                match c {
                    PathCmd::Move(x, y) => {
                        let (a, b) = map_pt(vp, s, tx, ty, x, y);
                        pb.move_to(a, b);
                    }
                    PathCmd::Line(x, y) => {
                        let (a, b) = map_pt(vp, s, tx, ty, x, y);
                        pb.line_to(a, b);
                    }
                    PathCmd::Cubic(x1, y1, x2, y2, x, y) => {
                        let (a1, b1) = map_pt(vp, s, tx, ty, x1, y1);
                        let (a2, b2) = map_pt(vp, s, tx, ty, x2, y2);
                        let (a, b) = map_pt(vp, s, tx, ty, x, y);
                        pb.cubic_to(a1, b1, a2, b2, a, b);
                    }
                    PathCmd::Close => { pb.close(); has_close = true; }
                }
            }
            if *closed && !has_close { pb.close(); }
        }
        IrShape::Text { .. } => return None,
    }
    pb.finish()
}

fn rect_mask(bb: BBox, vp: &Viewport, s: f32, tx: f32, ty: f32, w: u32, h: u32) -> Option<Mask> {
    let mut pb = PathBuilder::new();
    let pts = [(bb.min_x, bb.min_y), (bb.max_x, bb.min_y), (bb.max_x, bb.max_y), (bb.min_x, bb.max_y)];
    push_poly(&mut pb, &pts, vp, s, tx, ty, true);
    let path = pb.finish()?;
    let mut mask = Mask::new(w, h)?;
    mask.fill_path(&path, FillRule::Winding, true, Transform::identity());
    Some(mask)
}

fn build_pattern_tile(kind: PatternKind) -> Option<Pixmap> {
    let mut tile = Pixmap::new(16, 16)?;
    tile.fill(Color::TRANSPARENT);
    match kind {
        PatternKind::Hatch => {
            let mut p = Paint::default();
            p.set_color(Color::from_rgba8(30, 64, 90, 56)); // rgba(30,64,90,0.22)
            p.anti_alias = true;
            let st = Stroke { width: 1.4, ..Stroke::default() };
            for i in (-16..32).step_by(5) {
                let mut pb = PathBuilder::new();
                pb.move_to(i as f32, 0.0);
                pb.line_to((i + 16) as f32, 16.0);
                if let Some(path) = pb.finish() {
                    tile.stroke_path(&path, &p, &st, Transform::identity(), None);
                }
            }
        }
        PatternKind::Dots => {
            let mut p = Paint::default();
            p.set_color(Color::from_rgba8(30, 64, 90, 51)); // rgba(30,64,90,0.20)
            p.anti_alias = true;
            for i in (2..16).step_by(6) {
                for j in (2..16).step_by(6) {
                    let mut pb = PathBuilder::new();
                    pb.push_circle(i as f32, j as f32, 1.1);
                    if let Some(path) = pb.finish() {
                        tile.fill_path(&path, &p, FillRule::Winding, Transform::identity(), None);
                    }
                }
            }
        }
    }
    Some(tile)
}

fn make_gradient_shader(g: &Gradient, vp: &Viewport, s: f32, tx: f32, ty: f32, alpha_mul: f32) -> Option<Shader<'static>> {
    match g {
        Gradient::Linear { from, to, stops } => {
            let (x1, y1) = map_pt(vp, s, tx, ty, from.0, from.1);
            let (x2, y2) = map_pt(vp, s, tx, ty, to.0, to.1);
            let gs: Vec<GradientStop> = stops.iter()
                .map(|st| GradientStop::new(st.offset.clamp(0.0, 1.0) as f32, rgba_color(&st.color, alpha_mul)))
                .collect();
            LinearGradient::new(
                Point::from_xy(x1, y1), Point::from_xy(x2, y2),
                gs, SpreadMode::Pad, Transform::identity(),
            )
        }
        Gradient::Radial { center, radius, stops } => {
            let (cx, cy) = map_pt(vp, s, tx, ty, center.0, center.1);
            let r = ((*radius).max(1e-3) as f32) * s;
            let gs: Vec<GradientStop> = stops.iter()
                .map(|st| GradientStop::new(st.offset.clamp(0.0, 1.0) as f32, rgba_color(&st.color, alpha_mul)))
                .collect();
            RadialGradient::new(
                Point::from_xy(cx, cy), Point::from_xy(cx, cy), r,
                gs, SpreadMode::Pad, Transform::identity(),
            )
        }
    }
}

/// 3-pass box blur on alpha channel approximating SVG feGaussianBlur(stdDeviation).
fn box_blur_alpha(alpha: &mut [u8], w: usize, h: usize, radius: usize) {
    if radius == 0 || w == 0 || h == 0 { return; }
    let mut tmp = vec![0u8; alpha.len()];
    let div = (radius * 2 + 1) as u32;
    // Horizontal
    for y in 0..h {
        let row = y * w;
        let mut acc: u32 = (0..=radius).map(|k| alpha[row + k.min(w - 1)] as u32).sum::<u32>()
            + radius as u32 * alpha[row] as u32;
        for x in 0..w {
            tmp[row + x] = (acc / div) as u8;
            let remove = alpha[row + x.saturating_sub(radius)] as u32;
            let add = alpha[row + (x + radius + 1).min(w - 1)] as u32;
            acc = acc + add - remove;
        }
    }
    // Vertical
    for x in 0..w {
        let mut acc: u32 = (0..=radius).map(|k| tmp[k.min(h - 1) * w + x] as u32).sum::<u32>()
            + radius as u32 * tmp[x] as u32;
        for y in 0..h {
            alpha[y * w + x] = (acc / div) as u8;
            let remove = tmp[y.saturating_sub(radius) * w + x] as u32;
            let add = tmp[(y + radius + 1).min(h - 1) * w + x] as u32;
            acc = acc + add - remove;
        }
    }
}

fn render_shadow(
    pm: &mut Pixmap,
    path: &Path,
    do_fill: bool,
    stroke: Option<&Stroke>,
    shadow_px: f32,
    mask: Option<&Mask>,
    blend: tiny_skia::BlendMode,
) {
    let (w, h) = (pm.width(), pm.height());
    let Some(mut scratch) = Pixmap::new(w, h) else { return; };
    let mut sp = Paint::default();
    sp.set_color(Color::from_rgba8(255, 255, 255, 255));
    sp.anti_alias = true;
    if do_fill {
        scratch.fill_path(path, &sp, FillRule::Winding, Transform::identity(), mask);
    }
    if let Some(st) = stroke {
        scratch.stroke_path(path, &sp, st, Transform::identity(), mask);
    }
    let data = scratch.data_mut();
    let mut alpha: Vec<u8> = data.chunks_exact(4).map(|p| p[3]).collect();
    let sd = (shadow_px as f64) * 0.5;
    let r = ((sd * 3.0 * (std::f64::consts::TAU).sqrt() / 4.0) + 0.5).floor().max(1.0) as usize;
    let r2 = (r / 2).max(1);
    for _ in 0..3 {
        box_blur_alpha(&mut alpha, w as usize, h as usize, r2);
    }
    // Premultiplied shadow color #0f172a at opacity 0.28
    for (pix, &a) in data.chunks_exact_mut(4).zip(alpha.iter()) {
        let sa = (a as f32 * 0.28).round() as u8;
        let f = sa as f32 / 255.0;
        pix[0] = (15.0 * f).round() as u8;
        pix[1] = (23.0 * f).round() as u8;
        pix[2] = (42.0 * f).round() as u8;
        pix[3] = sa;
    }
    let mut p = PixmapPaint::default();
    p.blend_mode = blend;
    pm.draw_pixmap(0, 0, scratch.as_ref(), &p, Transform::identity(), mask);
}

/// 从 `DisplayOp` 指令流直接光栅化 RGBA（唯一执行路径）。
pub fn render_ir_rgba(ops: &[DisplayOp], vp: Viewport, opts: &RenderOptions) -> Result<Vec<u8>, String> {
    let mut pm = Pixmap::new(opts.width, opts.height).ok_or("Pixmap 创建失败")?;
    let bg = opts.background;
    pm.fill(Color::from_rgba8(bg[0], bg[1], bg[2], 255));
    let (s, tx, ty) = fit(&vp, opts.width, opts.height);

    let hatch_tile = build_pattern_tile(PatternKind::Hatch);
    let dots_tile = build_pattern_tile(PatternKind::Dots);

    for op in ops {
        if op.is_text() { continue; }
        let Some(path) = ir_shape_to_path(&op.shape, &vp, s, tx, ty) else { continue; };
        let mask = op.clip.and_then(|bb| rect_mask(bb, &vp, s, tx, ty, opts.width, opts.height));
        let blend = map_blend(op.composite);

        let closed_or_fill = matches!(op.shape, IrShape::Polygon { .. } | IrShape::Ellipse { .. })
            || matches!(op.shape, IrShape::Cubic { closed: true, .. })
            || op.paint.fill.is_some()
            || op.paint.gradient.is_some();

        let do_fill = closed_or_fill && (op.paint.gradient.is_some() || op.paint.fill.is_some());
        let stroke_opt = if op.paint.stroke_width > 0.0 && op.paint.stroke.is_some() {
            let dash = if op.paint.stroke_dash.is_empty() {
                None
            } else {
                StrokeDash::new(op.paint.stroke_dash.iter().map(|v| (*v as f32) * s).collect(), 0.0)
            };
            Some(Stroke {
                width: (op.paint.stroke_width as f32) * s,
                line_cap: LineCap::Round,
                line_join: LineJoin::Round,
                dash,
                ..Stroke::default()
            })
        } else { None };

        let use_layer = blend != tiny_skia::BlendMode::SourceOver;
        let mut layer_pm = if use_layer { Pixmap::new(opts.width, opts.height) } else { None };
        let dst: &mut Pixmap = layer_pm.as_mut().unwrap_or(&mut pm);
        let sub_blend = if use_layer { tiny_skia::BlendMode::SourceOver } else { blend };

        if op.shadow > 0.0 {
            render_shadow(dst, &path, do_fill || op.paint.pattern.is_some(), stroke_opt.as_ref(), op.shadow * s, mask.as_ref(), sub_blend);
        }

        if do_fill {
            let mut fill_paint = Paint::default();
            fill_paint.anti_alias = true;
            fill_paint.blend_mode = sub_blend;
            if let Some(g) = &op.paint.gradient {
                if let Some(shader) = make_gradient_shader(g, &vp, s, tx, ty, op.paint.fill_opacity) {
                    fill_paint.shader = shader;
                }
            } else if let Some(fc) = &op.paint.fill {
                fill_paint.set_color(rgba_color(fc, op.paint.fill_opacity));
            }
            dst.fill_path(&path, &fill_paint, FillRule::Winding, Transform::identity(), mask.as_ref());
        }

        if let Some(pat_kind) = op.paint.pattern {
            let tile_opt = match pat_kind {
                PatternKind::Hatch => hatch_tile.as_ref(),
                PatternKind::Dots => dots_tile.as_ref(),
            };
            if let Some(tile) = tile_opt {
                let pat_ts = Transform::from_scale(s, s)
                    .post_translate(tx - (vp.min_x as f32) * s, ty - (vp.min_y as f32) * s);
                let mut pp = Paint::default();
                pp.anti_alias = true;
                pp.blend_mode = sub_blend;
                pp.shader = Pattern::new(tile.as_ref(), SpreadMode::Repeat, FilterQuality::Bilinear, 1.0, pat_ts);
                dst.fill_path(&path, &pp, FillRule::Winding, Transform::identity(), mask.as_ref());
            }
        }

        if let (Some(st), Some(sc)) = (stroke_opt.as_ref(), op.paint.stroke.as_ref()) {
            let mut sp = Paint::default();
            sp.anti_alias = true;
            sp.blend_mode = sub_blend;
            sp.set_color(rgba_color(sc, 1.0));
            dst.stroke_path(&path, &sp, st, Transform::identity(), mask.as_ref());
        }

        if let Some(lp) = layer_pm {
            let mut pp = PixmapPaint::default();
            pp.blend_mode = blend;
            pm.draw_pixmap(0, 0, lp.as_ref(), &pp, Transform::identity(), None);
        }
    }
    Ok(pm.data().to_vec())
}

impl Renderer for SkiaRenderer {
    fn name(&self) -> &str { "tiny-skia" }
    fn render(&self, doc: &Document, vp: Viewport, opts: &RenderOptions) -> Result<RenderOutput, String> {
        let rgba = render_rgba(doc, vp, opts)?;
        let mut pm = Pixmap::new(opts.width, opts.height).ok_or("Pixmap 创建失败")?;
        pm.data_mut().copy_from_slice(&rgba);
        pm.encode_png().map(RenderOutput::Png).map_err(|e| format!("PNG 编码失败：{:?}", e))
    }
}

/// 兼容入口：内部唯一路径 `Document → DisplayList IR → render_ir_rgba`。
pub fn render_rgba(doc: &Document, vp: Viewport, opts: &RenderOptions) -> Result<Vec<u8>, String> {
    let mut ops = ir::build_display_list(doc, Theme::Delivery, RenderPurpose::Delivery, false);
    exporters::style::apply_current_style(&mut ops);
    render_ir_rgba(&ops, vp, opts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use commands::{Batch, Executor};
    #[test]
    fn skia_renders_valid_png_with_cubic_and_paint() {
        let mut d = Document::new();
        let ex = Executor { actor: "t".into() };
        ex.apply(&mut d, &Batch::from_json(r##"{"request_id":"t","revision":0,"commands":[
            {"op":"add_object","shape":"rect","corners":[[0,0],[100,0],[100,80],[0,80]],"paint":{"gradient":{"type":"linear","from":[0,0],"to":[100,80],"stops":[[0,"#dbeafe"],[1,"#fef3c7"]]},"stroke":"#1d5b8f","width":2,"pattern":"dots"}},
            {"op":"add_object","shape":"cubic_path","d":"M 10 100 C 40 60 80 140 120 90","closed":false,"paint":{"stroke":"#4a3626","width":3,"stroke_dash":[6,4]}},
            {"op":"add_object","shape":"ellipse","center":[150,40],"semi_major":30,"semi_minor":20,"rotation":0},
            {"op":"add_object","shape":"semantic_instance","label":"兔子","bbox":{"min_x":200,"min_y":10,"max_x":280,"max_y":90}}]}"##).unwrap()).unwrap();
        let opts = RenderOptions { width: 256, height: 192, ..RenderOptions::default() };
        let r = SkiaRenderer.render(&d, Viewport::of(&d, 20.0), &opts).unwrap();
        assert!(r.as_bytes().starts_with(b"\x89PNG\r\n\x1a\n"));
        let (ok, name) = crate::determinism_check(&d, &opts).unwrap();
        assert!(ok); assert_eq!(name, "tiny-skia");
    }
}

/// 读 PNG 为非预乘 RGBA（参考图矢量化的输入）。
pub fn load_png_rgba(path: &str) -> Result<(Vec<u8>, u32, u32), String> {
    let pm = Pixmap::load_png(path).map_err(|e| format!("读取 PNG 失败 {}：{}", path, e))?;
    let rgba = pm.pixels().iter().flat_map(|p| { let c = p.demultiply(); [c.red(), c.green(), c.blue(), c.alpha()] }).collect();
    Ok((rgba, pm.width(), pm.height()))
}
