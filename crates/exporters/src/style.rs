//! style: 开放式画风参数规范（StyleSpec）。
//!
//! 原则：画风**不是封闭枚举**——内置 `sketch` / `ink` / `tech` 三套默认预设作为起点，
//! 具体画风参数完全可由大模型输出或用户配置自由覆盖组合。

use crate::ir::DisplayOp;
use ink_core::PatternKind;

/// 开放式画风参数表：不改任何几何拓扑，仅在 `DisplayList IR` 输出前统一编译视觉样式。
#[derive(Clone, Debug, PartialEq)]
pub struct StyleSpec {
    pub name: String,
    pub stroke_width_mul: f64,
    pub fill_opacity_mul: f64,
    pub shadow_mul: f32,
    pub stroke_override: Option<String>,
    pub pattern_override: Option<PatternKind>,
    pub force_no_stroke_on_filled: bool,
    /// 确定性手绘微扰幅度（仅用于渲染后处理，0.0 表示纯净几何）。
    pub jitter: f64,
    /// 确定性交叉排线间距（> 0.0 时为填充区域叠加素描排线，不影响 DXF/STEP）。
    pub hatch_spacing: f64,
}

impl Default for StyleSpec {
    fn default() -> Self {
        Self {
            name: "default".into(),
            stroke_width_mul: 1.0,
            fill_opacity_mul: 1.0,
            shadow_mul: 1.0,
            stroke_override: None,
            pattern_override: None,
            force_no_stroke_on_filled: false,
            jitter: 0.0,
            hatch_spacing: 0.0,
        }
    }
}

impl StyleSpec {
    /// 三套默认预设（sketch / ink / tech）；未命中时回退 default，绝不硬限制自定义名称。
    pub fn preset(name: &str) -> Self {
        match name.to_ascii_lowercase().as_str() {
            "sketch" | "素描" => Self {
                name: "sketch".into(),
                stroke_width_mul: 1.05,
                fill_opacity_mul: 0.72,
                shadow_mul: 0.6,
                stroke_override: Some("#26211c".into()),
                pattern_override: Some(PatternKind::Hatch),
                force_no_stroke_on_filled: false,
                jitter: 0.85,
                hatch_spacing: 6.0,
            },
            "ink" | "水墨" => Self {
                name: "ink".into(),
                stroke_width_mul: 1.35,
                fill_opacity_mul: 0.68,
                shadow_mul: 0.0,
                stroke_override: Some("#1c1f24".into()),
                pattern_override: None,
                force_no_stroke_on_filled: true,
                jitter: 0.45,
                hatch_spacing: 0.0,
            },
            "tech" | "cad" | "工程" => Self {
                name: "tech".into(),
                stroke_width_mul: 1.15,
                fill_opacity_mul: 0.25,
                shadow_mul: 0.0,
                stroke_override: Some("#0f172a".into()),
                pattern_override: None,
                force_no_stroke_on_filled: false,
                jitter: 0.0,
                hatch_spacing: 0.0,
            },
            other => Self {
                name: other.into(),
                ..Self::default()
            },
        }
    }
}

/// 将开放式 `StyleSpec` 确定性地应用到 `DisplayOp` 指令流（跳过文字，保证可读性与 WCAG）。
pub fn apply_style(ops: &mut [DisplayOp], spec: &StyleSpec) {
    for op in ops.iter_mut() {
        if op.is_text() {
            continue;
        }
        if op.paint.stroke_width > 0.0 {
            op.paint.stroke_width = (op.paint.stroke_width * spec.stroke_width_mul).max(0.25);
        }
        op.paint.fill_opacity = (op.paint.fill_opacity * spec.fill_opacity_mul as f32).clamp(0.0, 1.0);
        op.shadow = (op.shadow * spec.shadow_mul).max(0.0);

        if spec.force_no_stroke_on_filled && (op.paint.fill.is_some() || op.paint.gradient.is_some()) {
            op.paint.stroke = None;
            op.paint.stroke_width = 0.0;
        } else if let Some(ref sc) = spec.stroke_override {
            if op.paint.stroke.is_some() {
                op.paint.stroke = Some(sc.clone());
            }
        }
        if spec.pattern_override.is_some() && (op.paint.fill.is_some() || op.paint.gradient.is_some()) {
            op.paint.pattern = spec.pattern_override;
        }
    }
}

fn hash_jitter(id: u64, idx: usize, amp: f64) -> (f64, f64) {
    let mut h = id.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (idx as u64).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    h = (h ^ (h >> 30)).wrapping_mul(0x94D0_49BB_1331_11EB);
    let dx = ((h & 0xFFFF) as f64 / 32767.5 - 1.0) * amp;
    let dy = (((h >> 16) & 0xFFFF) as f64 / 32767.5 - 1.0) * amp;
    (dx, dy)
}

fn jitter_cubic(d: &str, id: u64, amp: f64) -> String {
    let mut out = String::with_capacity(d.len());
    let mut num = String::new();
    let mut idx = 0usize;
    let mut pair = 0usize;
    let flush = |num: &mut String, out: &mut String, idx: &mut usize, pair: &mut usize| {
        if num.is_empty() { return; }
        if let Ok(v) = num.parse::<f64>() {
            let (dx, dy) = hash_jitter(id, *pair, amp);
            let j = if *idx % 2 == 0 { v + dx } else { v + dy };
            if *idx % 2 == 1 { *pair += 1; }
            *idx += 1;
            out.push_str(&format!("{:.4}", j));
        } else {
            out.push_str(num);
        }
        num.clear();
    };
    for ch in d.chars() {
        if ch.is_ascii_digit() || ch == '.' || ch == '-' || ch == '+' || ch == 'e' || ch == 'E' {
            num.push(ch);
        } else {
            flush(&mut num, &mut out, &mut idx, &mut pair);
            out.push(ch);
        }
    }
    flush(&mut num, &mut out, &mut idx, &mut pair);
    out
}

/// 确定性质感后处理 Pass：仅在渲染管线调用，DXF/STEP 不调用以保持几何绝对纯净。
pub fn apply_style_postprocess(ops: &mut [DisplayOp], spec: &StyleSpec) {
    apply_style(ops, spec);
    if spec.jitter <= 0.0 {
        return;
    }
    for op in ops.iter_mut() {
        if op.is_text() {
            continue;
        }
        match &mut op.shape {
            crate::ir::IrShape::Line { from, to } => {
                let (dx0, dy0) = hash_jitter(op.id, 0, spec.jitter);
                let (dx1, dy1) = hash_jitter(op.id, 1, spec.jitter);
                from.0 += dx0; from.1 += dy0;
                to.0 += dx1; to.1 += dy1;
            }
            crate::ir::IrShape::Poly { points } | crate::ir::IrShape::Polygon { points } => {
                for (i, p) in points.iter_mut().enumerate() {
                    let (dx, dy) = hash_jitter(op.id, i, spec.jitter);
                    p.0 += dx; p.1 += dy;
                }
            }
            crate::ir::IrShape::Ellipse { cx, cy, .. } => {
                let (dx, dy) = hash_jitter(op.id, 0, spec.jitter);
                *cx += dx; *cy += dy;
            }
            crate::ir::IrShape::Cubic { d, .. } => {
                *d = jitter_cubic(d, op.id, spec.jitter);
            }
            _ => {}
        }
    }
}

/// 当前画风：`INKFORGE_STYLE=sketch|ink|tech|自定义名`；未设置时保持默认平涂，回放字节不变。
pub fn current_style() -> StyleSpec {
    match std::env::var("INKFORGE_STYLE") {
        Ok(s) if !s.trim().is_empty() && s != "default" => StyleSpec::preset(s.trim()),
        _ => StyleSpec::default(),
    }
}

/// 视觉路径专用：默认画风不改指令流。
pub fn apply_current_style(ops: &mut [DisplayOp]) {
    let spec = current_style();
    if spec != StyleSpec::default() {
        apply_style_postprocess(ops, &spec);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::IrShape;
    use ink_core::{BlendMode, LayerRole, Origin, Paint};

    fn sample_op() -> DisplayOp {
        DisplayOp {
            id: 1,
            layer: "main".into(),
            role: LayerRole::Foreground,
            z: 0,
            label: "box".into(),
            shape: IrShape::Polygon { points: vec![(0.0, 0.0), (10.0, 0.0), (10.0, 10.0)] },
            paint: Paint {
                fill: Some("#aabbcc".into()),
                fill_opacity: 0.8,
                stroke: Some("#334455".into()),
                stroke_width: 1.5,
                ..Paint::default()
            },
            clip: None,
            composite: BlendMode::SourceOver,
            shadow: 4.0,
            origin: Origin::Geometric,
            confidence: 1.0,
            revision: 1,
            explanation: "test".into(),
        }
    }

    #[test]
    fn default_presets_and_custom_specs_work() {
        let mut ops_sketch = vec![sample_op()];
        apply_style(&mut ops_sketch, &StyleSpec::preset("sketch"));
        assert_eq!(ops_sketch[0].paint.pattern, Some(PatternKind::Hatch));
        assert_eq!(ops_sketch[0].paint.stroke.as_deref(), Some("#26211c"));

        let mut ops_ink = vec![sample_op()];
        apply_style(&mut ops_ink, &StyleSpec::preset("ink"));
        assert!(ops_ink[0].paint.stroke.is_none());
        assert_eq!(ops_ink[0].shadow, 0.0);

        let mut ops_tech = vec![sample_op()];
        apply_style(&mut ops_tech, &StyleSpec::preset("tech"));
        assert_eq!(ops_tech[0].paint.stroke.as_deref(), Some("#0f172a"));

        let custom = StyleSpec {
            name: "my-cyberpunk".into(),
            stroke_width_mul: 2.0,
            stroke_override: Some("#00ffcc".into()),
            ..StyleSpec::default()
        };
        let mut ops_custom = vec![sample_op()];
        apply_style(&mut ops_custom, &custom);
        assert_eq!(ops_custom[0].paint.stroke.as_deref(), Some("#00ffcc"));
        assert!((ops_custom[0].paint.stroke_width - 3.0).abs() < 1e-6);
    }

    #[test]
    fn sketch_postprocess_jitters_cubic_paths_used_by_motifs() {
        let mut op = sample_op();
        op.shape = IrShape::Cubic { d: "M 0 0 C 10 0 20 10 30 10".into(), closed: false };
        let before = op.shape.clone();
        let mut ops = vec![op];
        apply_style_postprocess(&mut ops, &StyleSpec::preset("sketch"));
        assert_ne!(ops[0].shape, before, "模板轮廓是 cubic，jitter 必须改到路径上");
        let IrShape::Cubic { d, .. } = &ops[0].shape else { panic!() };
        assert!(d.starts_with("M ") && d.contains(" C "), "{}", d);
    }

    #[test]
    fn default_style_leaves_ops_unchanged() {
        let op = sample_op();
        let mut ops = vec![op.clone()];
        apply_style_postprocess(&mut ops, &StyleSpec::default());
        assert_eq!(ops[0], op);
    }
}
