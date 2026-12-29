//! motifs：语义图元的参数化矢量绘制模板。
//!
//! 模板是数据（`MotifDef` JSON，见 `def.rs` 与 `assets/`）：label 解析到模板，
//! 坐标归一化到 0..1 后按包围盒缩放；无模板的 label 画虚线占位框，等待 define_motif 补齐。
//!
//! 关键：exporters / evidence / render(skia) 三处共用同一份 motif，
//! 才能保证"导出的 SVG = 内核光栅视图 = 所见即所得效果图"。

#[derive(Clone, Debug, PartialEq)]
pub struct Frame { pub x0: f64, pub y0: f64, pub x1: f64, pub y1: f64 }

impl Frame {
    pub fn w(&self) -> f64 { (self.x1 - self.x0).max(1e-6) }
    pub fn h(&self) -> f64 { (self.y1 - self.y0).max(1e-6) }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    Line([f64; 2], [f64; 2]),
    Poly(Vec<[f64; 2]>),           // 开放折线
    Polygon(Vec<[f64; 2]>),        // 闭合多边形
    Ellipse { cx: f64, cy: f64, rx: f64, ry: f64, rot: f64 },
    Cubic { d: String, closed: bool }, // 三次贝塞尔一等公民
}

mod assets;
mod def;
pub mod tether;
pub mod photo;
pub mod trace;
pub use def::{
    check_params, class_name, color_value, default_palette, file_stem, find, is_builtin, lint, unknown_transform_slots, xform_shape, library, check_spec, flatten, has_overlays, height_of, posed_height, is_riggable, is_rigged, rig_point, facing_dir, grip_pose_for, has_data_pose, action_names, load_dir, mentioned, normalize_d, parse_spec_card, spec_report, register, resolve, restore_user, split_label,
    unit_parts, user_def, ports_of, spec_path_misses, is_grip_pose, grip_pose, has_pose, with_params, is_hand, grip_anchor, tether_anchor, carried,
    Class, Delta, Facing, Fit, MotifDef, Params, PartDef, Pivot, Resolved, Spec, SpecRow, Summary, Xform,
};

/// 色调角色：实色角色取调色板颜色，叠层角色（Shade/Light/Shadow/Glow/Spec）是固定半透明色，
/// 叠在任何主色上都成立。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ink { Primary, Secondary, Skin, Hair, Accent, Metal, Dark, Line, Shade, Light, Shadow, Glow, Spec }

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Style {
    Outline, SoftFill, Dashed,
    /// 实心填充；`line` 时用调色板线色描边
    Fill { ink: Ink, line: bool },
    /// 细节线（褶皱、裂纹、眉毛），`w` 为相对基准线宽的倍数
    Stroke { ink: Ink, w: f32 },
}

impl Style {
    /// 接触投影不属于物体本身：不计入内容范围，也不参与障碍 / 证据线段。
    pub fn is_cast_shadow(&self) -> bool { matches!(self, Style::Fill { ink: Ink::Shadow, .. }) }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Palette {
    pub primary: String,
    pub secondary: String,
    pub skin: String,
    pub hair: String,
    pub accent: String,
    pub metal: String,
    pub dark: String,
    pub line: String,
}

impl Palette {
    /// 角色 → 颜色（叠层角色带 alpha，`#rrggbbaa`）。
    pub fn new(primary: &str, secondary: &str, accent: &str, line: &str) -> Palette {
        Palette {
            primary: primary.into(), secondary: secondary.into(), skin: "#d9a066".into(), hair: "#3b2a20".into(),
            accent: accent.into(), metal: "#d4a63a".into(), dark: "#2a1d17".into(), line: line.into(),
        }
    }
    pub fn color(&self, ink: Ink) -> &str {
        match ink {
            Ink::Primary => &self.primary, Ink::Secondary => &self.secondary, Ink::Skin => &self.skin,
            Ink::Hair => &self.hair, Ink::Accent => &self.accent, Ink::Metal => &self.metal,
            Ink::Dark => &self.dark, Ink::Line => &self.line,
            Ink::Shade => "#1e1b4b38", Ink::Light => "#ffffff4d", Ink::Shadow => "#1c191740",
            Ink::Glow => "#fcd34d4d", Ink::Spec => "#fffdf5",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub shape: Shape,
    pub style: Style,
    pub slot: Option<String>,
}

pub(crate) fn scale_cubic(d: &str, ox: f64, oy: f64, sx: f64, sy: f64) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut toks = d.split_whitespace().peekable();
    while let Some(t) = toks.next() {
        match t {
            "M" | "L" => {
                if let (Some(xs), Some(ys)) = (toks.next(), toks.next()) {
                    let x: f64 = xs.parse().unwrap_or(0.0);
                    let y: f64 = ys.parse().unwrap_or(0.0);
                    out.push(format!("{} {:.4} {:.4}", t, ox + x * sx, oy + y * sy));
                }
            }
            "C" => {
                let mut ns = [0.0f64; 6];
                for k in 0..6 { ns[k] = toks.next().and_then(|v| v.parse().ok()).unwrap_or(0.0); }
                out.push(format!("C {:.4} {:.4} {:.4} {:.4} {:.4} {:.4}",
                    ox + ns[0]*sx, oy + ns[1]*sy,
                    ox + ns[2]*sx, oy + ns[3]*sy,
                    ox + ns[4]*sx, oy + ns[5]*sy));
            }
            "Z" => out.push("Z".into()),
            _ => {}
        }
    }
    out.join(" ")
}

/// 归一化坐标 → 实际坐标。
/// `contain=true` 时等比缩放 + 水平居中 + 贴底（AnchorBottom），杜绝人物/动物被拉成细长椭圆；
/// `false` 时按包围盒拉伸，用于船壳、山洞、球冠这类本就要贴合锚框的几何模板。
fn scale(parts: Vec<Part>, f: &Frame, contain: bool) -> Vec<Part> {
    let (sx, sy) = (f.w(), f.h());
    let s = if contain { sx.min(sy) } else { 1.0 };
    let (ox, oy) = if contain { (f.x0 + (sx - s) / 2.0, f.y0 + (sy - s)) }
                   else { (f.x0, f.y0) };
    let (fx, fy) = if contain { (s, s) } else { (sx, sy) };
    let m = |q: [f64;2]| -> [f64;2] { [ox + q[0] * fx, oy + q[1] * fy] };
    parts.into_iter().map(|mut part| {
        part.shape = match part.shape {
            Shape::Line(a,b) => Shape::Line(m(a), m(b)),
            Shape::Poly(v) => Shape::Poly(v.into_iter().map(m).collect()),
            Shape::Polygon(v) => Shape::Polygon(v.into_iter().map(m).collect()),
            Shape::Ellipse { cx, cy, rx, ry, rot } => {
                let c = m([cx, cy]);
                Shape::Ellipse { cx: c[0], cy: c[1], rx: rx * fx, ry: ry * fy, rot }
            }
            Shape::Cubic { d, closed } => Shape::Cubic { d: scale_cubic(&d, ox, oy, fx, fy), closed },
        };
        part
    }).collect()
}

/// 模板默认调色板（显式 paint 的 fill / stroke 覆盖主色 / 线色）；无模板时用中性灰蓝。
/// 实例参数里的颜色角色（`primary=#hex`、`颜色=棕`）覆盖模板调色板。
pub fn palette(label: &str) -> Palette {
    let mut p = resolve(label).map(|r| r.palette.clone()).unwrap_or_else(default_palette);
    def::merge_palette(&mut p, &split_label(label).1.colors);
    p
}

/// 语义实例是否为等比 Contain 缩放（供 Hard Gates 畸变检测与渲染共用）。
pub fn is_contain_label(label: &str) -> bool { resolve(label).is_some_and(|r| r.fit == Fit::Contain) }

/// 模板单位坐标 → 实例锚框上的世界坐标（与绘制同一套 contain / stretch 映射）。
pub fn map_unit(label: &str, f: &Frame, u: f64, v: f64) -> (f64, f64) {
    let contain = is_contain_label(label);
    let (sx, sy) = (f.w(), f.h());
    let s = if contain { sx.min(sy) } else { 1.0 };
    let (ox, oy) = if contain { (f.x0 + (sx - s) / 2.0, f.y0 + (sy - s)) } else { (f.x0, f.y0) };
    let (fx, fy) = if contain { (s, s) } else { (sx, sy) };
    (ox + u * fx, oy + v * fy)
}

/// 模板语义类别；无模板返回 None。
pub fn class(label: &str) -> Option<Class> { resolve(label).map(|r| r.class) }

/// label 没有任何模板（内置 / 库 / 文档定义）时画虚线占位框，等待 define_motif 补齐。
pub fn is_placeholder(label: &str) -> bool { resolve(label).is_none() }

fn placeholder() -> Vec<Part> {
    vec![Part { shape: Shape::Polygon(vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]), style: Style::Dashed, slot: None }]
}

/// label → 绘制部件（已映射到锚框）。label 可带实例参数：`毛驴(facing=left, pose=walk, detail=1)`。
pub fn motif(label: &str, f: &Frame) -> Vec<Part> {
    match unit_parts(label) {
        Some((r, parts)) => scale(parts, f, r.fit == Fit::Contain),
        None => scale(placeholder(), f, false),
    }
}

fn flatten_cubic_str(d: &str, segs: usize) -> Vec<((f64, f64), (f64, f64))> {
    let mut out = Vec::new();
    let mut toks = d.split_whitespace().peekable();
    let mut cur = (0.0f64, 0.0f64);
    let mut start = (0.0f64, 0.0f64);
    while let Some(t) = toks.next() {
        match t {
            "M" => {
                let x: f64 = toks.next().and_then(|v| v.parse().ok()).unwrap_or(0.0);
                let y: f64 = toks.next().and_then(|v| v.parse().ok()).unwrap_or(0.0);
                cur = (x, y); start = (x, y);
            }
            "L" => {
                let x: f64 = toks.next().and_then(|v| v.parse().ok()).unwrap_or(0.0);
                let y: f64 = toks.next().and_then(|v| v.parse().ok()).unwrap_or(0.0);
                out.push((cur, (x, y))); cur = (x, y);
            }
            "C" => {
                let mut ns = [0.0f64; 6];
                for k in 0..6 { ns[k] = toks.next().and_then(|v| v.parse().ok()).unwrap_or(0.0); }
                let (p0, mut prev) = (cur, cur);
                for i in 1..=segs.max(1) {
                    let u = i as f64 / segs.max(1) as f64;
                    let mu = 1.0 - u;
                    let px = mu*mu*mu*p0.0 + 3.0*mu*mu*u*ns[0] + 3.0*mu*u*u*ns[2] + u*u*u*ns[4];
                    let py = mu*mu*mu*p0.1 + 3.0*mu*mu*u*ns[1] + 3.0*mu*u*u*ns[3] + u*u*u*ns[5];
                    out.push((prev, (px, py)));
                    prev = (px, py);
                }
                cur = (ns[4], ns[5]);
            }
            "Z" => { out.push((cur, start)); cur = start; }
            _ => {}
        }
    }
    out
}

/// 把 Part 转成线段集合（供 evidence 的确定性光栅化与障碍 bbox 使用）。
pub fn to_segments(parts: &[Part]) -> Vec<((f64,f64),(f64,f64))> {
    let mut out = Vec::new();
    for part in parts.iter().filter(|p| !p.style.is_cast_shadow()) {
        if let Shape::Cubic { d, closed } = &part.shape {
            let mut segs = flatten_cubic_str(d, 16);
            if *closed && !d.contains('Z') {
                if let (Some(first), Some(last)) = (segs.first(), segs.last()) {
                    segs.push((last.1, first.0));
                }
            }
            out.extend(segs);
            continue;
        }
        let pts: Vec<[f64;2]> = match &part.shape {
            Shape::Line(a,b) => vec![*a,*b],
            Shape::Poly(v) | Shape::Polygon(v) => v.clone(),
            Shape::Ellipse{cx,cy,rx,ry,rot} => {
                let (co,si) = (rot.cos(), rot.sin());
                (0..64).map(|i| { let t = i as f64/64.0*std::f64::consts::TAU;
                    let (u,w) = (rx*t.cos(), ry*t.sin());
                    [*cx + u*co - w*si, *cy + u*si + w*co] }).collect()
            }
            Shape::Cubic { .. } => unreachable!(),
        };
        if pts.is_empty() { continue; }
        for w in pts.windows(2) { out.push(((w[0][0],w[0][1]),(w[1][0],w[1][1]))); }
        if matches!(&part.shape, Shape::Polygon(_) | Shape::Ellipse{..}) {
            if let (Some(&a), Some(&b)) = (pts.first(), pts.last()) {
                out.push(((b[0],b[1]),(a[0],a[1])));
            }
        }
    }
    out
}

/// 模板在给定锚框内实际画出的内容范围 [x0, y0, x1, y1]（等比模板会小于锚框）。
pub fn content_bbox(label: &str, f: &Frame) -> Option<[f64; 4]> {
    let segs = to_segments(&motif(label, f));
    let mut it = segs.iter().flat_map(|(a, b)| [*a, *b]);
    let first = it.next()?;
    Some(it.fold([first.0, first.1, first.0, first.1], |b, (x, y)| {
        [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)]
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_templates_are_data_and_unknown_labels_are_placeholders() {
        assert_eq!(assets::BUILTIN.len(), 37);
        for (file, text) in assets::BUILTIN {
            let d = MotifDef::from_json(text).unwrap_or_else(|e| panic!("{}: {}", file, e));
            assert_eq!(MotifDef::from_json(&d.to_json()).unwrap(), d, "{} 往返无损", file);
        }
        assert_eq!(class("大盗"), Some(Class::Character));
        assert_eq!(resolve("大盗").unwrap().parts.len(), resolve("阿里巴巴").unwrap().parts.len() + 2, "大盗 = 阿里巴巴 + 弯刀");
        assert!(is_placeholder("板书标题") && is_placeholder("未知物件"));
    }
    #[test]
    fn contain_motif_content_is_smaller_than_frame_and_bottom_anchored() {
        let c = content_bbox("阿里巴巴", &Frame { x0: 0.0, y0: 0.0, x1: 45.0, y1: 100.0 }).unwrap();
        assert!(c[3] - c[1] < 50.0, "等比模板在窄高框里按 min(w,h) 绘制：{:?}", c);
        assert!(c[3] > 90.0, "贴底：{:?}", c);
        let s = content_bbox("山洞", &Frame { x0: 0.0, y0: 0.0, x1: 200.0, y1: 100.0 }).unwrap();
        assert!(s[2] - s[0] > 170.0 && s[3] - s[1] > 90.0, "拉伸模板贴合锚框：{:?}", s);
    }
    #[test]
    fn known_labels_produce_real_geometry() {
        let f = Frame { x0: 0., y0: 0., x1: 100., y1: 100. };
        for label in ["船体/舷弧","救生圈","阿里巴巴","兔子","乌龟","山洞/芝麻开门","四十大盗与油罐","树林","大山","球冠示意","毛驴","仿真毛驴侧视"] {
            let parts = motif(label, &f);
            assert!(!parts.is_empty());
            let segs = to_segments(&parts);
            assert!(segs.len() >= 4, "{} 只有 {} 段", label, segs.len());
            for s in &segs {
                assert!(s.0.0 >= -1.0 && s.0.0 <= 101.0 && s.1.0 >= -1.0 && s.1.0 <= 101.0);
            }
        }
    }
    #[test]
    fn cast_shadow_is_drawn_but_excluded_from_geometry() {
        let f = Frame { x0: 0., y0: 0., x1: 100., y1: 100. };
        for label in ["山洞", "岩石", "灌木", "毛驴", "阿里巴巴"] {
            let parts = motif(label, &f);
            assert!(parts.iter().any(|p| p.style.is_cast_shadow()), "{} 缺接触阴影", label);
            let solid: Vec<Part> = parts.iter().filter(|p| !p.style.is_cast_shadow()).cloned().collect();
            assert_eq!(to_segments(&parts), to_segments(&solid), "{} 的阴影进入了几何/关系范围", label);
        }
    }
    #[test]
    fn every_tone_role_resolves_to_a_color() {
        for label in ["毛驴", "阿里巴巴", "山洞", "未知物件"] {
            let pal = palette(label);
            for ink in [Ink::Primary, Ink::Secondary, Ink::Skin, Ink::Hair, Ink::Accent, Ink::Metal, Ink::Dark,
                        Ink::Line, Ink::Shade, Ink::Light, Ink::Shadow, Ink::Glow, Ink::Spec] {
                let c = pal.color(ink);
                assert!(c.starts_with('#') && (c.len() == 7 || c.len() == 9), "{} {:?} -> {}", label, ink, c);
            }
        }
    }
    #[test]
    fn unknown_label_falls_back_to_dashed_box() {
        let f = Frame { x0: 10., y0: 20., x1: 60., y1: 90. };
        let parts = motif("未知物件", &f);
        assert_eq!(parts.len(), 1);
        assert_eq!(parts[0].style, Style::Dashed);
        assert_eq!(to_segments(&parts).len(), 4);
    }
    #[test]
    fn scaling_is_linear() {
        let a = motif("兔子", &Frame{x0:0.,y0:0.,x1:10.,y1:10.});
        let b = motif("兔子", &Frame{x0:0.,y0:0.,x1:100.,y1:100.});
        let (sa, sb) = (to_segments(&a), to_segments(&b));
        assert_eq!(sa.len(), sb.len());
        assert!((sb[0].0.0 - sa[0].0.0*10.0).abs() < 1e-6);
    }
}
