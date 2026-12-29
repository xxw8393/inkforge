//! solver: 轻量 2D 几何约束求解器。
//!
//! 让模型或上层只声明几何关系（同心、固定距离、等半径、外切、水平/垂直、对称），
//! 由内核用确定性迭代投影算出精确坐标，消除尺寸不一与像素级错位。

use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq)]
pub struct Node2D {
    pub x: f64,
    pub y: f64,
    pub r: f64,
    pub fixed: bool,
}

impl Node2D {
    pub fn new(x: f64, y: f64) -> Self {
        Self { x, y, r: 0.0, fixed: false }
    }
    pub fn circle(x: f64, y: f64, r: f64) -> Self {
        Self { x, y, r, fixed: false }
    }
    pub fn fixed(mut self) -> Self {
        self.fixed = true;
        self
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Constraint {
    Concentric(String, String),
    Distance(String, String, f64),
    EqualRadius(String, String),
    TangentExternal(String, String),
    Horizontal(String, String),
    Vertical(String, String),
    SymmetricX(String, String, f64),
}

#[derive(Clone, Debug, PartialEq)]
pub struct SolveReport {
    pub iterations: usize,
    pub max_residual: f64,
    pub converged: bool,
}

#[derive(Clone, Debug, Default)]
pub struct ConstraintGraph {
    pub nodes: HashMap<String, Node2D>,
    pub constraints: Vec<Constraint>,
}

impl ConstraintGraph {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_node(&mut self, id: impl Into<String>, node: Node2D) {
        self.nodes.insert(id.into(), node);
    }

    pub fn add_constraint(&mut self, c: Constraint) {
        self.constraints.push(c);
    }

    /// 迭代投影求解：确定性、无外部依赖，适合本地实时运行。
    pub fn solve(&mut self, max_iters: usize, tol: f64) -> SolveReport {
        let mut max_residual = 0.0;
        let mut iterations = 0;

        for iter in 0..max_iters {
            iterations = iter + 1;
            max_residual = 0.0;

            for c in &self.constraints {
                match c {
                    Constraint::Concentric(a, b) => {
                        let (Some(na), Some(nb)) = (self.nodes.get(a).cloned(), self.nodes.get(b).cloned()) else { continue };
                        let dx = nb.x - na.x;
                        let dy = nb.y - na.y;
                        let err = dx.hypot(dy);
                        if err > max_residual { max_residual = err; }
                        let (wa, wb) = weights(na.fixed, nb.fixed);
                        if let Some(n) = self.nodes.get_mut(a) { n.x += dx * wa; n.y += dy * wa; }
                        if let Some(n) = self.nodes.get_mut(b) { n.x -= dx * wb; n.y -= dy * wb; }
                    }
                    Constraint::Distance(a, b, target) => {
                        let (Some(na), Some(nb)) = (self.nodes.get(a).cloned(), self.nodes.get(b).cloned()) else { continue };
                        let dx = nb.x - na.x;
                        let dy = nb.y - na.y;
                        let dist = dx.hypot(dy).max(1e-9);
                        let diff = dist - *target;
                        if diff.abs() > max_residual { max_residual = diff.abs(); }
                        let (ux, uy) = (dx / dist, dy / dist);
                        let (wa, wb) = weights(na.fixed, nb.fixed);
                        if let Some(n) = self.nodes.get_mut(a) { n.x += ux * diff * wa; n.y += uy * diff * wa; }
                        if let Some(n) = self.nodes.get_mut(b) { n.x -= ux * diff * wb; n.y -= uy * diff * wb; }
                    }
                    Constraint::EqualRadius(a, b) => {
                        let (Some(na), Some(nb)) = (self.nodes.get(a).cloned(), self.nodes.get(b).cloned()) else { continue };
                        let diff = nb.r - na.r;
                        if diff.abs() > max_residual { max_residual = diff.abs(); }
                        let (wa, wb) = weights(na.fixed, nb.fixed);
                        if let Some(n) = self.nodes.get_mut(a) { n.r += diff * wa; }
                        if let Some(n) = self.nodes.get_mut(b) { n.r -= diff * wb; }
                    }
                    Constraint::TangentExternal(a, b) => {
                        let (Some(na), Some(nb)) = (self.nodes.get(a).cloned(), self.nodes.get(b).cloned()) else { continue };
                        let target = na.r + nb.r;
                        let dx = nb.x - na.x;
                        let dy = nb.y - na.y;
                        let dist = dx.hypot(dy).max(1e-9);
                        let diff = dist - target;
                        if diff.abs() > max_residual { max_residual = diff.abs(); }
                        let (ux, uy) = (dx / dist, dy / dist);
                        let (wa, wb) = weights(na.fixed, nb.fixed);
                        if let Some(n) = self.nodes.get_mut(a) { n.x += ux * diff * wa; n.y += uy * diff * wa; }
                        if let Some(n) = self.nodes.get_mut(b) { n.x -= ux * diff * wb; n.y -= uy * diff * wb; }
                    }
                    Constraint::Horizontal(a, b) => {
                        let (Some(na), Some(nb)) = (self.nodes.get(a).cloned(), self.nodes.get(b).cloned()) else { continue };
                        let dy = nb.y - na.y;
                        if dy.abs() > max_residual { max_residual = dy.abs(); }
                        let (wa, wb) = weights(na.fixed, nb.fixed);
                        if let Some(n) = self.nodes.get_mut(a) { n.y += dy * wa; }
                        if let Some(n) = self.nodes.get_mut(b) { n.y -= dy * wb; }
                    }
                    Constraint::Vertical(a, b) => {
                        let (Some(na), Some(nb)) = (self.nodes.get(a).cloned(), self.nodes.get(b).cloned()) else { continue };
                        let dx = nb.x - na.x;
                        if dx.abs() > max_residual { max_residual = dx.abs(); }
                        let (wa, wb) = weights(na.fixed, nb.fixed);
                        if let Some(n) = self.nodes.get_mut(a) { n.x += dx * wa; }
                        if let Some(n) = self.nodes.get_mut(b) { n.x -= dx * wb; }
                    }
                    Constraint::SymmetricX(a, b, axis_x) => {
                        let (Some(na), Some(nb)) = (self.nodes.get(a).cloned(), self.nodes.get(b).cloned()) else { continue };
                        let target_bx = 2.0 * axis_x - na.x;
                        let dx = target_bx - nb.x;
                        let dy = na.y - nb.y;
                        let err = dx.hypot(dy);
                        if err > max_residual { max_residual = err; }
                        let (wa, wb) = weights(na.fixed, nb.fixed);
                        if let Some(n) = self.nodes.get_mut(a) { n.x += dx * wa; n.y -= dy * wa; }
                        if let Some(n) = self.nodes.get_mut(b) { n.x += dx * wb; n.y += dy * wb; }
                    }
                }
            }

            if max_residual <= tol {
                break;
            }
        }

        SolveReport {
            iterations,
            max_residual,
            converged: max_residual <= tol,
        }
    }
}

fn weights(fix_a: bool, fix_b: bool) -> (f64, f64) {
    match (fix_a, fix_b) {
        (true, true) => (0.0, 0.0),
        (true, false) => (0.0, 1.0),
        (false, true) => (1.0, 0.0),
        (false, false) => (0.5, 0.5),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn solves_concentric_distance_tangent_and_symmetry() {
        let mut g = ConstraintGraph::new();
        g.add_node("origin", Node2D::circle(0.0, 0.0, 10.0).fixed());
        g.add_node("bore", Node2D::circle(3.0, -4.0, 4.0));
        g.add_node("hole_r", Node2D::circle(12.0, 2.0, 2.0));
        g.add_node("hole_l", Node2D::circle(-9.0, -1.0, 3.5));

        g.add_constraint(Constraint::Concentric("origin".into(), "bore".into()));
        g.add_constraint(Constraint::Distance("origin".into(), "hole_r".into(), 20.0));
        g.add_constraint(Constraint::Horizontal("origin".into(), "hole_r".into()));
        g.add_constraint(Constraint::SymmetricX("hole_r".into(), "hole_l".into(), 0.0));
        g.add_constraint(Constraint::EqualRadius("hole_r".into(), "hole_l".into()));

        let report = g.solve(64, 1e-4);
        assert!(report.converged, "residual={}", report.max_residual);
        assert!((g.nodes["bore"].x - 0.0).abs() < 1e-3);
        assert!((g.nodes["hole_r"].x - 20.0).abs() < 1e-3);
        assert!((g.nodes["hole_l"].x + 20.0).abs() < 1e-3);
        assert!((g.nodes["hole_r"].r - g.nodes["hole_l"].r).abs() < 1e-3);
    }
}
