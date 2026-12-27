//! chinese: 多笔画中文字符识别骨架（零模型、确定性、可训练）。
//! 用笔画方向直方图 + 结构特征做模板匹配，覆盖一组结构简单的常用字。
//! 明确边界：不是通用中文 OCR，复杂字/连笔仍需 ONNX 或端侧墨水 SDK。

use crate::{Candidate, Domain, Recognizer};
use ink_core::{Origin, Point, Stroke};
use grouping::StrokeGroup;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Features {
    pub stroke_count: f64,   // 笔画数
    pub aspect: f64,         // 宽高比
    pub dir_hist: [f64; 8],  // 8 方向直方图（按笔长加权）
    pub total_len: f64,      // 总笔长 / 对角
    pub closed: f64,         // 闭合笔画数
    pub dots: f64,           // 极短笔画数（点/撇）
    pub crossings: f64,      // 粗略交点数
}

fn seg_len(p: &[Point]) -> f64 {
    p.windows(2).map(|w| w[0].dist(&w[1])).sum()
}
fn dir_of(p: &Point, q: &Point) -> usize {
    let a = (q.y - p.y).atan2(q.x - p.x);
    let t = if a < 0.0 { a + std::f64::consts::TAU } else { a };
    ((t / (std::f64::consts::TAU / 8.0)).round() as usize) % 8
}
fn cross(a: (f64, f64), b: (f64, f64), c: (f64, f64), d: (f64, f64)) -> bool {
    let o = |p: (f64,f64), q: (f64,f64), r: (f64,f64)| (q.0-p.0)*(r.1-p.1) - (q.1-p.1)*(r.0-p.0);
    let (o1, o2, o3, o4) = (o(a,b,c), o(a,b,d), o(c,d,a), o(c,d,b));
    o1 * o2 < 0.0 && o3 * o4 < 0.0
}

pub fn extract(strokes: &[Stroke]) -> Features {
    let mut f = Features::default();
    let mut all: Vec<(f64, f64)> = Vec::new();
    for s in strokes { for p in &s.points { all.push((p.x, p.y)); } }
    if all.is_empty() { return f; }
    let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for &(x, y) in &all { x0 = x0.min(x); y0 = y0.min(y); x1 = x1.max(x); y1 = y1.max(y); }
    let diag = ((x1-x0).powi(2) + (y1-y0).powi(2)).sqrt().max(1e-6);
    // 钳制：零高度/零宽度的退化笔画在整体缩放时 ln(aspect) 会漂移，破坏尺度不变性。
    f.aspect = ((x1 - x0).max(1e-6) / (y1 - y0).max(1e-6)).clamp(1e-3, 1e3);
    f.stroke_count = strokes.len() as f64;
    let mut segs: Vec<((f64,f64),(f64,f64))> = Vec::new();
    for s in strokes {
        let l = seg_len(&s.points);
        f.total_len += l / diag;
        if l / diag < 0.08 { f.dots += 1.0; }
        if s.points.len() > 2 && s.points[0].dist(s.points.last().unwrap()) / diag < 0.18 { f.closed += 1.0; }
        for w in s.points.windows(2) {
            let d = w[0].dist(&w[1]);
            f.dir_hist[dir_of(&w[0], &w[1])] += d / diag;
        }
        for w in s.points.windows(2) { segs.push(((w[0].x,w[0].y),(w[1].x,w[1].y))); }
    }
    // 归一化直方图
    let sum: f64 = f.dir_hist.iter().sum::<f64>().max(1e-6);
    for d in &mut f.dir_hist { *d /= sum; }
    // 粗略交点（不同笔画之间）
    let mut n: f64 = 0.0;
    for i in 0..segs.len() { for j in i+1..segs.len() {
        if cross(segs[i].0, segs[i].1, segs[j].0, segs[j].1) { n += 1.0; }
    }}
    f.crossings = (n / 8.0).min(1.5);
    f
}

fn dist(a: &Features, b: &Features) -> f64 {
    let mut d = 0.0;
    d += 0.30 * (a.stroke_count - b.stroke_count).abs() / 4.0;
    d += 0.10 * (a.aspect.ln() - b.aspect.ln()).abs().min(1.5);
    d += 0.10 * (a.total_len - b.total_len).abs();
    d += 0.10 * (a.closed - b.closed).abs();
    d += 0.05 * (a.dots - b.dots).abs();
    d += 0.05 * (a.crossings - b.crossings).abs();
    for i in 0..8 { d += 0.30 * (a.dir_hist[i] - b.dir_hist[i]).abs() / 8.0; }
    d.min(2.0)
}

#[derive(Clone, Debug)]
pub struct CharTemplate { pub name: String, pub features: Features }

fn strokes_of(defs: &[&[(f64, f64)]]) -> Vec<Stroke> {
    defs.iter().enumerate().map(|(i, pts)| Stroke {
        id: i as u64 + 1, tool: ink_core::Tool::Pen,
        points: pts.iter().enumerate().map(|(k, &(x, y))| Point::new(x, y, (i*20+k) as u64, 1.0)).collect(),
    }).collect()
}

/// 内置模板：结构简单的常用字/部件，用折线笔画定义。
pub fn builtin_templates() -> Vec<CharTemplate> {
    let h = &[(0.,0.), (100.,0.)][..];
    let v = &[(50.,0.), (50.,100.)][..];
    let box4: &[(f64,f64)] = &[(0.,0.), (100.,0.), (100.,100.), (0.,100.), (0.,0.)];
    let defs: Vec<(&str, Vec<&[(f64,f64)]>)> = vec![
        ("一", vec![h]),
        ("二", vec![&[(0.,25.),(100.,25.)], &[(0.,75.),(100.,75.)]]),
        ("三", vec![&[(0.,15.),(100.,15.)], &[(0.,50.),(100.,50.)], &[(0.,85.),(100.,85.)]]),
        ("十", vec![h, v]),
        ("丁", vec![&[(0.,10.),(100.,10.)], &[(60.,10.),(60.,100.),(40.,95.)]]),
        ("上", vec![v, &[(20.,55.),(100.,55.)], &[(0.,100.),(100.,100.)]]),
        ("下", vec![&[(0.,10.),(100.,10.)], &[(55.,10.),(55.,95.)], &[(70.,35.),(85.,55.)]]),
        ("口", vec![box4]),
        ("日", vec![box4, &[(0.,50.),(100.,50.)]]),
        ("山", vec![&[(0.,0.),(0.,100.)], &[(0.,100.),(100.,100.)], &[(100.,100.),(100.,0.)], v]),
        ("川", vec![&[(10.,0.),(10.,100.)], &[(50.,10.),(45.,100.)], &[(90.,0.),(95.,100.)]]),
        ("人", vec![&[(50.,0.),(20.,100.)], &[(50.,10.),(90.,100.)]]),
        ("大", vec![&[(0.,35.),(100.,35.)], &[(50.,0.),(20.,100.)], &[(50.,10.),(90.,100.)]]),
        ("木", vec![&[(0.,35.),(100.,35.)], v, &[(50.,40.),(15.,100.)], &[(50.,40.),(85.,100.)]]),
        ("土", vec![&[(0.,30.),(100.,30.)], v, &[(0.,100.),(100.,100.)]]),
    ];
    defs.into_iter().map(|(name, d)| CharTemplate {
        name: name.into(), features: extract(&strokes_of(&d)),
    }).collect()
}

#[derive(Clone, Debug)]
pub struct ChineseRecognizer { pub templates: Vec<CharTemplate> }

impl Default for ChineseRecognizer {
    fn default() -> Self { ChineseRecognizer { templates: builtin_templates() } }
}

impl ChineseRecognizer {
    /// 用户纠正即标注：把该组笔迹存成该字符的新模板
    pub fn train(&mut self, name: &str, strokes: &[Stroke]) {
        self.templates.retain(|t| t.name != name);
        self.templates.push(CharTemplate { name: name.into(), features: extract(strokes) });
    }
    pub fn matches(&self, strokes: &[Stroke]) -> Vec<(String, f32)> {
        let f = extract(strokes);
        let mut out: Vec<(String, f32)> = self.templates.iter()
            .map(|t| (t.name.clone(), (1.0 - dist(&f, &t.features) / 1.2).max(0.0) as f32))
            .collect();
        out.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap());
        out.truncate(3);
        out
    }
}

impl Recognizer for ChineseRecognizer {
    type Output = String;
    fn domain(&self) -> Domain { Domain::Text }
    fn propose(&self, g: &StrokeGroup) -> Vec<Candidate<String>> {
        self.matches(&g.strokes).into_iter().map(|(v, c)| Candidate {
            value: v, confidence: c, origin: Origin::Geometric, // 确定性模板匹配
            explanation: format!("多笔画特征模板匹配（{} 笔，8 方向直方图+结构特征）", g.strokes.len()),
        }).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn s(defs: &[&[(f64,f64)]]) -> Vec<Stroke> { strokes_of(defs) }
    #[test]
    fn recognizes_simple_chars() {
        let r = ChineseRecognizer::default();
        let cases: Vec<(&str, Vec<&[(f64,f64)]>)> = vec![
            ("一", vec![&[(0.,0.),(100.,0.)]]),
            ("十", vec![&[(0.,0.),(100.,0.)], &[(50.,0.),(50.,100.)]]),
            ("口", vec![&[(0.,0.),(100.,0.),(100.,100.),(0.,100.),(0.,0.)]]),
        ];
        for (want, defs) in cases {
            let m = r.matches(&s(&defs));
            assert_eq!(m[0].0, want, "{} -> {:?}", want, m);
            assert!(m[0].1 > 0.8);
        }
    }
    #[test]
    fn training_adds_personal_template() {
        let mut r = ChineseRecognizer::default();
        let custom = s(&[&[(0.,0.),(30.,30.),(60.,0.)]]);
        r.train("我的记号", &custom);
        assert_eq!(r.matches(&custom)[0].0, "我的记号");
    }
    #[test]
    fn scale_invariant_features() {
        let a = extract(&s(&[&[(0.,0.),(100.,0.)]]));
        let b = extract(&s(&[&[(500.,500.),(900.,500.)]]));
        assert!(dist(&a, &b) < 0.02);
    }
}
