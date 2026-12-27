//! recognizers: 文字 / 图形 / 工程 三域共用一个 trait，前置路由层。
//! 概率引擎不常驻绘制路径：只有几何层拿不准或用户显式触发才升级。

pub mod chinese;
pub mod gesture;

use geom_snap::{classify, should_escalate, FitResult, SnapOptions};
use grouping::{closure_ratio, group_bursts, group_lines, StrokeGroup, IDLE_MS};
use ink_core::{Element, Origin, Stroke};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Domain { Text, Shape, Engineering }

#[derive(Clone, Debug)]
pub struct Candidate<T> {
    pub value: T,
    pub confidence: f32,
    pub origin: Origin,
    pub explanation: String,
}

/// 三个域实现同一个 trait；调度器眼里完全对称。
pub trait Recognizer {
    type Output;
    fn domain(&self) -> Domain;
    fn propose(&self, group: &StrokeGroup) -> Vec<Candidate<Self::Output>>;
}

// ---------- 图形域：零模型热路径 ----------

pub struct ShapeRecognizer { pub options: SnapOptions }

impl Default for ShapeRecognizer {
    fn default() -> Self { Self { options: SnapOptions::default() } }
}

impl Recognizer for ShapeRecognizer {
    type Output = Element;
    fn domain(&self) -> Domain { Domain::Shape }
    fn propose(&self, g: &StrokeGroup) -> Vec<Candidate<Element>> {
        let mut out = Vec::new();
        for s in &g.strokes {
            if let Some(fit) = classify(&s.points, &self.options) {
                out.push(Candidate {
                    confidence: fit.confidence,
                    origin: if fit.residual >= 0.8 { Origin::ModelGuess } else { Origin::Geometric },
                    explanation: fit.explanation.clone(),
                    value: fit.element,
                });
            }
        }
        out
    }
}

/// 升级阀门：几何层拟合残差过高才允许进冷路径。
pub fn needs_escalation(fit: &FitResult) -> bool { should_escalate(fit) }

// ---------- 文字域：模板/骨架（真实字符识别器可插拔替换） ----------

pub struct TextRecognizer;

impl Recognizer for TextRecognizer {
    type Output = String;
    fn domain(&self) -> Domain { Domain::Text }
    fn propose(&self, g: &StrokeGroup) -> Vec<Candidate<String>> {
        // 骨架：分行 + 行内恢复笔序；真实字符识别（ONNX / SDK）以同 trait 实现替换。
        // 这里不假装识别汉字，只输出结构化行信息，避免"模型推测伪装成确定"。
        let lines = group_lines(&g.strokes);
        lines.iter().enumerate().map(|(i, l)| Candidate {
            value: format!("<line {} : {} strokes>", i + 1, l.len()),
            confidence: 0.0,
            origin: Origin::ModelGuess,
            explanation: "待接入文字识别器（ONNX / tract / 端侧 SDK）".into(),
        }).collect()
    }
}

// ---------- 工程域：闭合度、角点、视图线索 ----------

pub struct EngineeringRecognizer { pub options: SnapOptions }

impl Default for EngineeringRecognizer {
    fn default() -> Self { Self { options: SnapOptions::default() } }
}

impl Recognizer for EngineeringRecognizer {
    type Output = Element;
    fn domain(&self) -> Domain { Domain::Engineering }
    fn propose(&self, g: &StrokeGroup) -> Vec<Candidate<Element>> {
        let mut out = Vec::new();
        for s in &g.strokes {
            let cr = closure_ratio(s);
            if cr <= self.options.closed_gap_ratio {
                if let Some(fit) = classify(&s.points, &self.options) {
                    out.push(Candidate {
                        confidence: fit.confidence, origin: Origin::Geometric,
                        explanation: format!("闭合度 {:.3}；{}", cr, fit.explanation),
                        value: fit.element,
                    });
                }
            }
        }
        out
    }
}

/// 路由层：按显式模式 / 用户选择 / 笔画特征分派，绝不让一个引擎通吃。
pub struct Router {
    pub shape: ShapeRecognizer,
    pub engineering: EngineeringRecognizer,
    pub text: TextRecognizer,
    pub chinese: chinese::ChineseRecognizer,
    pub gesture: gesture::GestureRecognizer,
    pub mode: Domain,
}

impl Default for Router {
    fn default() -> Self {
        Router {
            shape: ShapeRecognizer::default(), engineering: EngineeringRecognizer::default(),
            text: TextRecognizer, chinese: chinese::ChineseRecognizer::default(),
            gesture: gesture::GestureRecognizer::default(), mode: Domain::Shape,
        }
    }
}

impl Router {
    /// 返回 (图元, 是否升级到冷路径)
    pub fn route(&self, strokes: &[Stroke]) -> (Vec<Candidate<Element>>, bool) {
        let groups = group_bursts(strokes, IDLE_MS);
        let mut out = Vec::new();
        let mut escalate = false;
        for g in &groups {
            match self.mode {
                Domain::Shape => {
                    for c in self.shape.propose(g) { out.push(c); }
                    for s in &g.strokes {
                        if let Some(f) = classify(&s.points, &self.shape.options) {
                            if needs_escalation(&f) { escalate = true; }
                        }
                    }
                }
                Domain::Engineering => { out.extend(self.engineering.propose(g)); }
                Domain::Text => {
                    // 文字域不产出几何图元；候选由 route_text 单独给出
                    if !self.route_text_group(g).is_empty() { escalate = true; }
                }
            }
        }
        (out, escalate)
    }

    /// 文字域候选：单笔走 $1 手势，多笔走中文字符特征模板。
    /// 纯几何模板匹配，返回 top-3 让人确认（不擅自替换）。
    pub fn route_text_group(&self, g: &StrokeGroup) -> Vec<Candidate<String>> {
        if g.strokes.len() == 1 { self.gesture.propose(g) } else { self.chinese.propose(g) }
    }
    pub fn route_text(&self, strokes: &[Stroke]) -> Vec<Candidate<String>> {
        group_bursts(strokes, IDLE_MS).iter()
            .flat_map(|g| self.route_text_group(g)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ink_core::{Point, Tool};
    fn s(id: u64, pts: Vec<(f64, f64, u64)>) -> Stroke {
        Stroke { id, tool: Tool::Pen,
            points: pts.into_iter().map(|(x, y, t)| Point::new(x, y, t, 1.0)).collect() }
    }
    #[test]
    fn router_shape_domain_is_geometric_and_deterministic() {
        let r = Router::default();
        let v = vec![s(1, vec![(0., 0., 0), (30., 0.4, 10), (60., 0., 20)])];
        let (a, esc) = r.route(&v);
        let (b, _) = r.route(&v);
        assert_eq!(a.len(), 1);
        assert_eq!(a[0].value, b[0].value);
        assert_eq!(a[0].origin, Origin::Geometric);
        assert!(!esc);
    }
}
