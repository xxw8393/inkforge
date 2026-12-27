//! $1 Unistroke Recognizer：纯几何、零模型、可训练模板。
//! 作为 TextRecognizer 骨架的第一块真实实现：单笔手势 → 字符/命令名。
//! 明确边界：只认单笔手势，不认几千字符集；中文整字仍需 ONNX/端侧 SDK。

use crate::{Candidate, Domain, Recognizer};
use grouping::StrokeGroup;
use ink_core::{Origin, Point};

const N: usize = 64;
const SIZE: f64 = 250.0;
const PHI: f64 = 0.6180339887498949;

type Path = Vec<(f64, f64)>;

pub fn centroid(p: &Path) -> (f64, f64) {
    let n = p.len() as f64;
    (p.iter().map(|v| v.0).sum::<f64>() / n, p.iter().map(|v| v.1).sum::<f64>() / n)
}

pub fn resample(p: &Path, n: usize) -> Path {
    let total: f64 = p.windows(2).map(|w| dist(w[0], w[1])).sum();
    if total < 1e-9 { return vec![p[0]; n]; }
    let step = total / (n - 1) as f64;
    let mut out = vec![p[0]];
    let mut acc = 0.0; let mut target = step; let mut seg = 1;
    while out.len() < n - 1 && seg < p.len() {
        let d = dist(p[seg - 1], p[seg]);
        if acc + d >= target {
            let r = (target - acc) / d;
            out.push((p[seg-1].0 + r * (p[seg].0 - p[seg-1].0),
                      p[seg-1].1 + r * (p[seg].1 - p[seg-1].1)));
            target += step;
        } else { acc += d; seg += 1; }
    }
    out.push(*p.last().unwrap());
    while out.len() < n { out.push(*p.last().unwrap()); }
    out
}
fn dist(a: (f64, f64), b: (f64, f64)) -> f64 { ((a.0-b.0).powi(2) + (a.1-b.1).powi(2)).sqrt() }

pub fn indicative_angle(p: &Path) -> f64 {
    let c = centroid(p);
    (c.1 - p[0].1).atan2(c.0 - p[0].0)
}
pub fn rotate_by(p: &Path, a: f64) -> Path {
    let c = centroid(p);
    p.iter().map(|&(x, y)| (
        (x - c.0) * a.cos() - (y - c.1) * a.sin() + c.0,
        (x - c.0) * a.sin() + (y - c.1) * a.cos() + c.1,
    )).collect()
}
pub fn scale_to(p: &Path, size: f64) -> Path {
    let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for &(x, y) in p { x0 = x0.min(x); y0 = y0.min(y); x1 = x1.max(x); y1 = y1.max(y); }
    // 等比缩放（长边 = size）：避免细长笔迹的轻微抖动被非等比拉伸放大
    let s = size / (x1 - x0).max(y1 - y0).max(1e-6);
    p.iter().map(|&(x, y)| ((x - x0) * s, (y - y0) * s)).collect()
}
pub fn translate_to_origin(p: &Path) -> Path {
    let c = centroid(p);
    p.iter().map(|&(x, y)| (x - c.0, y - c.1)).collect()
}
pub fn normalize(p: &Path) -> Path {
    let q = resample(p, N);
    let q = rotate_by(&q, -indicative_angle(&q));
    translate_to_origin(&scale_to(&q, SIZE))
}
fn path_dist(a: &Path, b: &Path) -> f64 {
    a.iter().zip(b).map(|(p, q)| dist(*p, *q)).sum::<f64>() / a.len() as f64
}
fn distance_at_angle(p: &Path, t: &Path, a: f64) -> f64 { path_dist(&rotate_by(p, a), t) }
fn golden_search(p: &Path, t: &Path) -> f64 {
    let mut a = -0.7853981633974483; let mut b = 0.7853981633974483;
    let mut x1 = PHI * a + (1.0 - PHI) * b; let mut f1 = distance_at_angle(p, t, x1);
    let mut x2 = (1.0 - PHI) * a + PHI * b; let mut f2 = distance_at_angle(p, t, x2);
    for _ in 0..24 {
        if f1 < f2 { b = x2; x2 = x1; f2 = f1; x1 = PHI * a + (1.0 - PHI) * b; f1 = distance_at_angle(p, t, x1); }
        else { a = x1; x1 = x2; f1 = f2; x2 = (1.0 - PHI) * a + PHI * b; f2 = distance_at_angle(p, t, x2); }
    }
    f1.min(f2)
}

#[derive(Clone, Debug)]
pub struct Template { pub name: String, pub path: Path, pub angle: f64 }

/// 内置模板：单笔手势（可作字符/编辑命令）。用折线点集定义，归一化后存储。
pub fn builtin_templates() -> Vec<Template> {
    let defs: Vec<(&str, Vec<(f64, f64)>)> = vec![
        ("横线/减号", vec![(0., 0.), (100., 0.)]),
        ("竖线/1", vec![(0., 0.), (0., 100.)]),
        ("勾/对", vec![(0., 50.), (35., 90.), (100., 0.)]),
        ("叉/删除", vec![(0., 0.), (100., 100.), (100., 0.), (0., 100.)]),
        ("尖角/小于", vec![(100., 0.), (0., 50.), (100., 100.)]),
        ("L/直角", vec![(0., 0.), (0., 100.), (100., 100.)]),
        ("V", vec![(0., 0.), (50., 100.), (100., 0.)]),
        ("上箭头", vec![(50., 0.), (0., 60.), (30., 60.), (30., 100.), (70., 100.), (70., 60.), (100., 60.), (50., 0.)]),
    ];
    defs.into_iter().map(|(name, p)| {
        let a = indicative_angle(&resample(&p, N));
        Template { name: name.into(), path: normalize(&p), angle: a }
    }).collect()
}

#[derive(Clone, Debug)]
pub struct GestureMatch { pub name: String, pub score: f64 }

#[derive(Clone, Debug)]
pub struct GestureRecognizer { pub templates: Vec<Template> }

impl Default for GestureRecognizer {
    fn default() -> Self { GestureRecognizer { templates: builtin_templates() } }
}

impl GestureRecognizer {
    /// 从笔迹训练新模板（用户"告诉它意图"即标注数据）
    pub fn train(&mut self, name: &str, pts: &[Point]) {
        let p: Path = pts.iter().map(|q| (q.x, q.y)).collect();
        if p.len() >= 2 {
            self.templates.retain(|t| t.name != name);
            let a = indicative_angle(&resample(&p, N));
            self.templates.push(Template { name: name.into(), path: normalize(&p), angle: a });
        }
    }
    pub fn recognize(&self, pts: &[Point]) -> Vec<GestureMatch> {
        if pts.len() < 2 { return Vec::new(); }
        let p: Path = pts.iter().map(|q| (q.x, q.y)).collect();
        let q = normalize(&p);
        let input_angle = indicative_angle(&resample(&p, N));
        let half = 0.5 * (SIZE * SIZE + SIZE * SIZE).sqrt();
        let mut out: Vec<GestureMatch> = self.templates.iter().map(|t| {
            // $1 本身旋转不变；方向惩罚让"减号 vs 1""L vs V"这类方向敏感手势可区分
            let mut d = (input_angle - t.angle).abs() % std::f64::consts::TAU;
            if d > std::f64::consts::PI { d = std::f64::consts::TAU - d; }
            let penalty = 0.25 * d.min(std::f64::consts::PI - d) / (std::f64::consts::PI / 2.0);
            GestureMatch { name: t.name.clone(), score: (1.0 - golden_search(&q, &t.path) / half - penalty).max(0.0) }
        }).collect();
        out.sort_by(|a, b| b.score.partial_cmp(&a.score).unwrap());
        out.truncate(3);
        out
    }
}

impl Recognizer for GestureRecognizer {
    type Output = String;
    fn domain(&self) -> Domain { Domain::Text }
    fn propose(&self, g: &StrokeGroup) -> Vec<Candidate<String>> {
        // 单笔手势：取组内第一笔；多笔留给文字识别器
        let s = match g.strokes.first() { Some(s) => s, None => return Vec::new() };
        self.recognize(&s.points).into_iter().map(|m| Candidate {
            value: m.name, confidence: m.score.max(0.0) as f32,
            origin: Origin::Geometric, // 模板匹配是确定性几何，不伪装成模型推测
            explanation: " $1 单笔模板匹配 + 黄金分割角度搜索".into(),
        }).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ink_core::{Stroke, Tool};
    fn s(pts: Vec<(f64, f64)>) -> StrokeGroup {
        StrokeGroup { bbox: Default::default(), reason: "test".into(),
            strokes: vec![Stroke { id: 1, tool: Tool::Pen,
                points: pts.iter().enumerate().map(|(i, &(x, y))| Point::new(x, y, i as u64, 1.0)).collect() }] }
    }
    #[test]
    fn recognizes_trained_gesture() {
        let mut r = GestureRecognizer::default();
        let mut noisy: Vec<(f64, f64)> = (0..20).map(|i| (i as f64 * 5.0, (i as f64 * 0.4).sin() * 2.0)).collect();
        noisy.push((100., 0.));
        let g = s(noisy.clone());
        let top = r.propose(&g)[0].clone();
        assert_eq!(top.value, "横线/减号");
        assert!(top.confidence > 0.7);
        // 用户纠正即标注
        r.train("我的自定义笔势", &g.strokes[0].points);
        assert!(r.propose(&g).iter().any(|c| c.value == "我的自定义笔势" && c.confidence > 0.95));
    }
    #[test]
    fn normalization_is_invariant_to_scale_and_translation() {
        let a = normalize(&(0..20).map(|i| (i as f64, 0.)).collect::<Vec<_>>());
        let b = normalize(&(0..20).map(|i| (1000. + i as f64 * 7.0, 500.)).collect::<Vec<_>>());
        assert!(path_dist(&a, &b) < 1e-6);
    }
}
