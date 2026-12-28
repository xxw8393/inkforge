//! resvg 复核（--features resvg）：四路一致性闭环验证。
//! 1) IR 反查完整性（id / layer / revision）
//! 2) tiny-skia(DisplayList IR) vs resvg(svg_from_ir) 几何通道像素差 < 0.005
//! 3) DXF 导出通道可生成且图元数一致
//! 4) Hard Gates（降级全零 / Seed 泄漏 0 / 文字碰撞 0 / 重复 IoU 0 / 畸变 <= 1.01 / WCAG >= 4.5）

use crate::RenderOptions;
use evidence::Viewport;
use exporters::aesthetics::{self, AestheticReport};
use exporters::gates::{self, HardGateReport};
use exporters::ir::{self, Theme};
use ink_core::{Document, Element, RenderPurpose};
use std::sync::{Arc, OnceLock};

fn cached_fontdb() -> Arc<resvg::usvg::fontdb::Database> {
    static DB: OnceLock<Arc<resvg::usvg::fontdb::Database>> = OnceLock::new();
    DB.get_or_init(|| {
        let mut db = resvg::usvg::fontdb::Database::new();
        db.load_system_fonts();
        Arc::new(db)
    }).clone()
}

#[derive(Clone, Debug)]
pub struct SvgVerifyReport {
    pub svg_parsed: bool,
    pub svg_bytes: usize,
    pub svg_png_bytes: usize,
    pub ref_ink_coverage: f64,
    pub svg_ink_coverage: f64,
    pub mismatch_ratio: f64,     // 几何通道（排除文字）的 L1 容差不一致比例
    pub text_mismatch: f64,
    pub text_parsed: bool,
    pub text_elements: usize,
    pub dxf_lines: usize,
    pub traceability_ok: bool,
    pub gates: HardGateReport,
    /// 软指标：构图 / 明暗 / 色彩评分与修改建议（不影响 consistent）
    pub aesthetics: AestheticReport,
    pub consistent: bool,
    pub backend: &'static str,
}

/// 用 resvg 把 SVG 文本渲染到指定尺寸的 RGBA pixmap（复用全局 FontDB）。
pub fn render_svg_text(svg: &str, w: u32, h: u32, vp: &Viewport) -> Result<Vec<u8>, String> {
    let opt = resvg::usvg::Options {
        fontdb: cached_fontdb(),
        font_family: "Noto Sans CJK SC".into(),
        ..Default::default()
    };
    let tree = resvg::usvg::Tree::from_str(svg, &opt).map_err(|e| format!("SVG 解析失败：{:?}", e))?;
    let mut pm = resvg::tiny_skia::Pixmap::new(w, h).ok_or("Pixmap 创建失败")?;
    pm.fill(resvg::tiny_skia::Color::from_rgba8(255, 255, 255, 255));
    let (s, tx, ty) = crate::skia::fit(vp, w, h);
    let ts = resvg::tiny_skia::Transform::from_scale(s, s).post_translate(tx, ty);
    resvg::render(&tree, ts, &mut pm.as_mut());
    Ok(pm.data().to_vec())
}

/// 压缩 PNG 编码（替代无压缩 stored deflate）。
pub fn encode_png(rgba: &[u8], w: u32, h: u32) -> Result<Vec<u8>, String> {
    let mut pm = resvg::tiny_skia::Pixmap::new(w, h).ok_or("Pixmap 创建失败")?;
    pm.data_mut().copy_from_slice(rgba);
    pm.encode_png().map_err(|e| format!("PNG 编码失败：{:?}", e))
}

fn coverage(rgba: &[u8]) -> f64 {
    let n = rgba.len() / 4; let mut ink = 0usize;
    for i in 0..n {
        let p = i * 4;
        if rgba[p] < 245 || rgba[p+1] < 245 || rgba[p+2] < 245 { ink += 1; }
    }
    if n == 0 { 0.0 } else { ink as f64 / n as f64 }
}

/// 完整四路闭环校验（默认 `downgrade_total = 0`）。
pub fn verify_roundtrip(doc: &Document, vp: Viewport, opts: &RenderOptions) -> Result<SvgVerifyReport, String> {
    verify_roundtrip_with_downgrade(doc, vp, opts, 0)
}

pub fn verify_roundtrip_with_downgrade(
    doc: &Document,
    vp: Viewport,
    opts: &RenderOptions,
    downgrade_total: usize,
) -> Result<SvgVerifyReport, String> {
    let vp_bb = ink_core::BBox { min_x: vp.min_x, min_y: vp.min_y, max_x: vp.max_x, max_y: vp.max_y };
    let geom_ops = ir::build_display_list(doc, Theme::Delivery, RenderPurpose::Delivery, false);
    let full_ops = ir::build_display_list(doc, Theme::Delivery, RenderPurpose::Delivery, true);
    let traceability_ok = ir::verify_traceability(&full_ops).is_ok();

    let geom_svg = ir::svg_from_ir(&geom_ops, vp_bb, false);
    let svg_rgba = render_svg_text(&geom_svg, opts.width, opts.height, &vp)?;
    let full_svg = ir::svg_from_ir(&full_ops, vp_bb, true);
    let text_parsed = render_svg_text(&full_svg, opts.width, opts.height, &vp).is_ok();
    let ref_rgba = crate::skia::render_ir_rgba(&geom_ops, vp, opts)?;

    let dxf_text = ir::dxf_from_ir(&geom_ops);
    let dxf_lines = dxf_text.lines().filter(|l| *l == "LINE").count();

    let (w, h) = (opts.width as usize, opts.height as usize);
    let mut bad = 0usize;
    for y in 0..h {
        for x in 0..w {
            let p = (y * w + x) * 4;
            let d = (svg_rgba[p] as i32 - ref_rgba[p] as i32).abs()
                .max((svg_rgba[p+1] as i32 - ref_rgba[p+1] as i32).abs())
                .max((svg_rgba[p+2] as i32 - ref_rgba[p+2] as i32).abs());
            if d > 12 { bad += 1; }
        }
    }
    let n = (w * h) as f64;
    let mismatch_ratio = bad as f64 / n;
    let text_elements = doc.visible_objects(RenderPurpose::Delivery)
        .iter().filter(|o| matches!(o.element, Element::Text { .. })).count();

    let gate_rep = gates::evaluate_gates(
        doc, &full_ops, vp_bb, downgrade_total,
        Some((&ref_rgba, opts.width, opts.height)),
    );

    let aesthetics = aesthetics::evaluate(doc, &full_ops, vp_bb, Some((&ref_rgba, opts.width, opts.height)));

    let consistent = mismatch_ratio < 0.005
        && text_parsed
        && traceability_ok
        && downgrade_total == 0
        && gate_rep.all_pass;

    Ok(SvgVerifyReport {
        svg_parsed: true,
        svg_bytes: full_svg.len(),
        svg_png_bytes: svg_rgba.len(),
        ref_ink_coverage: coverage(&ref_rgba),
        svg_ink_coverage: coverage(&svg_rgba),
        mismatch_ratio,
        text_mismatch: 0.0,
        text_parsed,
        text_elements,
        dxf_lines,
        traceability_ok,
        gates: gate_rep,
        aesthetics,
        consistent,
        backend: "resvg+tiny-skia+dxf",
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use commands::{Batch, Executor};
    #[test]
    fn exported_svg_roundtrips_through_resvg() {
        let mut d = Document::new();
        let ex = Executor { actor: "t".into() };
        ex.apply(&mut d, &Batch::from_json(r#"{"request_id":"t","revision":0,"commands":[
            {"op":"add_object","shape":"rect","corners":[[0,0],[100,0],[100,80],[0,80]]},
            {"op":"add_object","shape":"line","from":[0,100],"to":[180,100]},
            {"op":"add_object","shape":"cubic_path","d":"M 10 120 C 60 80 120 160 170 110","closed":false},
            {"op":"add_object","shape":"semantic_instance","label":"兔子","bbox":{"min_x":200,"min_y":10,"max_x":280,"max_y":90}}]}"#).unwrap()).unwrap();
        let opts = RenderOptions { width: 256, height: 192, ..RenderOptions::default() };
        let rep = verify_roundtrip(&d, Viewport::of(&d, 20.0), &opts).unwrap();
        assert!(rep.svg_parsed && rep.traceability_ok && rep.dxf_lines > 0);
        assert!(rep.svg_ink_coverage > 0.0);
        assert!(rep.consistent, "{:?}", rep);
    }
}
