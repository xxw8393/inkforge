//! 特征树 / 参数化历史：依赖图重算、失效特征标记但保留其余模型。

use crate::expr::{eval, eval_table, Env, Parameter};
use crate::profiles;
use ink_core::Document;
use std::collections::HashMap;

pub type FeatureId = u64;

#[derive(Clone, Debug)]
pub enum FeatureKind {
    Sketch { object_id: u64, points: usize },
    Extrude { base: FeatureId, depth_expr: String },
    Fillet { target: FeatureId, radius_expr: String },
    Pattern { base: FeatureId, count: u32 },
}

impl FeatureKind {
    pub fn name(&self) -> &'static str {
        match self { FeatureKind::Sketch { .. } => "Sketch", FeatureKind::Extrude { .. } => "Extrude",
                     FeatureKind::Fillet { .. } => "Fillet", FeatureKind::Pattern { .. } => "Pattern" }
    }
    pub fn expr(&self) -> Option<&str> {
        match self {
            FeatureKind::Extrude { depth_expr, .. } => Some(depth_expr),
            FeatureKind::Fillet { radius_expr, .. } => Some(radius_expr),
            _ => None,
        }
    }
    pub fn deps(&self) -> Vec<FeatureId> {
        match self {
            FeatureKind::Extrude { base, .. } | FeatureKind::Fillet { target: base, .. }
            | FeatureKind::Pattern { base, .. } => vec![*base],
            _ => vec![],
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum FeatureStatus { Valid, Failed(String) }

#[derive(Clone, Debug)]
pub struct Feature { pub id: FeatureId, pub kind: FeatureKind, pub status: FeatureStatus }

#[derive(Clone, Debug)]
pub struct RebuildReport {
    pub revision_note: String,
    pub evaluated: HashMap<String, f64>,
    pub param_errors: Vec<(String, String)>,
    pub valid: Vec<FeatureId>,
    pub failed: Vec<(FeatureId, String)>,
    pub recomputed: Vec<FeatureId>,
}

#[derive(Clone, Debug, Default)]
pub struct FeatureTree {
    pub features: Vec<Feature>,
    pub params: HashMap<String, Parameter>,
    pub next_id: FeatureId,
}

impl FeatureTree {
    pub fn new() -> Self { FeatureTree { features: Vec::new(), params: HashMap::new(), next_id: 1 } }

    pub fn add_param(&mut self, name: &str, p: Parameter) { self.params.insert(name.into(), p); }

    pub fn set_param(&mut self, name: &str, expr: &str) -> bool {
        if let Some(p) = self.params.get_mut(name) { p.expr = expr.into(); true } else { false }
    }

    pub fn push(&mut self, kind: FeatureKind) -> FeatureId {
        let id = self.next_id; self.next_id += 1;
        self.features.push(Feature { id, kind, status: FeatureStatus::Valid });
        id
    }

    /// 从场景的闭合轮廓构造初始特征树：每个轮廓一个 Sketch，首个轮廓接一个 Extrude。
    pub fn from_document(doc: &Document, depth_expr: &str) -> Self {
        let mut t = FeatureTree::new();
        t.add_param("base_length", Parameter { expr: "100".into(), unit: "mm".into(), min: 1.0, max: 1000.0 });
        t.add_param("thickness", Parameter { expr: "base_length * 0.08".into(), unit: "mm".into(), min: 0.1, max: 500.0 });
        let ps = profiles(doc);
        let mut first: Option<FeatureId> = None;
        for (oid, v) in &ps {
            let id = t.push(FeatureKind::Sketch { object_id: *oid, points: v.len() });
            if first.is_none() { first = Some(id); }
        }
        if let Some(b) = first { t.push(FeatureKind::Extrude { base: b, depth_expr: depth_expr.into() }); }
        t
    }

    /// 重算：参数求值 → 按依赖顺序检查 → 下游失效，其余特征保留。
    pub fn rebuild(&mut self) -> RebuildReport {
        let (evaluated, param_errors) = eval_table(&self.params);
        let env = Env { vars: evaluated.clone() };
        let mut recomputed = Vec::new();
        let mut failed = Vec::new();
        let mut valid = Vec::new();
        // 特征按 id 递增即拓扑序（构造时保证依赖在前）
        let mut ids: Vec<FeatureId> = self.features.iter().map(|f| f.id).collect();
        ids.sort_unstable();
        let mut bad: HashMap<FeatureId, String> = HashMap::new();
        for id in &ids {
            let idx = self.features.iter().position(|f| f.id == *id).unwrap();
            let kind = self.features[idx].kind.clone();
            recomputed.push(*id);
            // 上游失效传染
            let mut reason: Option<String> = None;
            for d in kind.deps() {
                if let Some(r) = bad.get(&d) { reason = Some(format!("上游特征 {} 失效：{}", d, r)); break; }
            }
            // 参数错误不全局传染：由各特征自己的表达式求值暴露（见下），
            // 这样 Sketch / 不依赖该参数的特征仍保留，符合"标记失效但保留其余模型"。
            if reason.is_none() {
                if let Some(e) = kind.expr() {
                    match eval(e, &env) {
                        Ok(v) if v > 0.0 => {}
                        Ok(v) => reason = Some(format!("{} 求值非正：{:.3}", kind.name(), v)),
                        Err(er) => reason = Some(format!("{} 表达式错误：{:?}", kind.name(), er)),
                    }
                }
            }
            if let Some(r) = reason {
                bad.insert(*id, r.clone());
                failed.push((*id, r.clone()));
                self.features[idx].status = FeatureStatus::Failed(r);
            } else {
                self.features[idx].status = FeatureStatus::Valid;
                valid.push(*id);
            }
        }
        RebuildReport {
            revision_note: format!("features={} params={}", self.features.len(), self.params.len()),
            evaluated, param_errors, valid, failed, recomputed,
        }
    }

    /// 取可用于挤出的深度值（依赖已重算的参数）
    pub fn extrude_depth(&self, evaluated: &HashMap<String, f64>) -> Option<f64> {
        let env = Env { vars: evaluated.clone() };
        for f in &self.features {
            if let FeatureKind::Extrude { depth_expr, .. } = &f.kind {
                return eval(depth_expr, &env).ok();
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rebuild_propagates_failure_but_keeps_others() {
        let mut t = FeatureTree::new();
        t.add_param("d", Parameter { expr: "10".into(), unit: "mm".into(), min: 0.0, max: 100.0 });
        let s = t.push(FeatureKind::Sketch { object_id: 1, points: 4 });
        t.push(FeatureKind::Extrude { base: s, depth_expr: "d".into() });
        t.push(FeatureKind::Fillet { target: s, radius_expr: "2".into() });
        let r = t.rebuild();
        assert!(r.failed.is_empty()); assert_eq!(r.valid.len(), 3);
        t.set_param("d", "9999"); // 越界
        let r2 = t.rebuild();
        assert!(!r2.param_errors.is_empty());
        assert_eq!(r2.valid.len(), 2, "Sketch 与不依赖该参数的 Fillet 应保留");
        assert!(!r2.failed.is_empty());
    }
    #[test]
    fn parameter_change_recomputes_downstream() {
        let mut t = FeatureTree::new();
        t.add_param("d", Parameter { expr: "10".into(), unit: "mm".into(), min: 0.0, max: 1000.0 });
        let s = t.push(FeatureKind::Sketch { object_id: 1, points: 4 });
        t.push(FeatureKind::Extrude { base: s, depth_expr: "d * 2".into() });
        let r = t.rebuild();
        assert_eq!(t.extrude_depth(&r.evaluated), Some(20.0));
        t.set_param("d", "25");
        let r2 = t.rebuild();
        assert_eq!(t.extrude_depth(&r2.evaluated), Some(50.0));
        assert_eq!(r2.recomputed.len(), 2);
    }
}
