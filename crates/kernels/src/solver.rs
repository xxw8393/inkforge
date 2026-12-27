//! 2D 草图约束求解：阻尼 Gauss–Newton + 数值 Jacobian + 秩判定。
//! 纯数值实现，可判欠约束 / 过约束，规模数千点内可控。

#[derive(Clone, Debug)]
pub struct SketchState { pub pts: Vec<(f64, f64)>, pub fixed: Vec<bool> }

impl SketchState {
    pub fn new(pts: Vec<(f64, f64)>) -> Self {
        let fixed = vec![false; pts.len()]; SketchState { pts, fixed }
    }
    pub fn fix(&mut self, i: usize) { if i < self.fixed.len() { self.fixed[i] = true; } }
}

#[derive(Clone, Debug)]
pub enum Constraint {
    Coincident { a: usize, b: usize },
    Distance { a: usize, b: usize, d: f64 },
    Horizontal { a: usize, b: usize },
    Vertical { a: usize, b: usize },
    Parallel { a: usize, b: usize, c: usize, d: usize },
    Perpendicular { a: usize, b: usize, c: usize, d: usize },
    EqualLength { a: usize, b: usize, c: usize, d: usize },
    PointAt { a: usize, x: f64, y: f64 },
}

#[derive(Clone, Debug, PartialEq)]
pub enum SolveStatus {
    Converged { dof: usize },
    UnderConstrained { dof: usize },
    OverConstrained { redundant: usize },
    Failed,
}

#[derive(Clone, Debug)]
pub struct SolveReport {
    pub status: SolveStatus,
    pub rms: f64,
    pub iterations: usize,
    pub residual_count: usize,
    pub rank: usize,
    pub dof: usize,
}

fn scale_of(s: &SketchState) -> f64 {
    let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for &(x, y) in &s.pts { x0 = x0.min(x); y0 = y0.min(y); x1 = x1.max(x); y1 = y1.max(y); }
    ((x1 - x0).powi(2) + (y1 - y0).powi(2)).sqrt().max(1.0)
}

fn vars(s: &SketchState) -> Vec<(usize, usize)> {
    (0..s.pts.len()).filter(|&i| !s.fixed[i]).flat_map(|i| vec![(i, 0), (i, 1)]).collect()
}
fn get_var(s: &SketchState, v: (usize, usize)) -> f64 { if v.1 == 0 { s.pts[v.0].0 } else { s.pts[v.0].1 } }
fn set_var(s: &mut SketchState, v: (usize, usize), x: f64) {
    if v.1 == 0 { s.pts[v.0].0 = x } else { s.pts[v.0].1 = x }
}

/// 归一化残差向量；每个约束贡献一条或多条方程。
pub fn residuals(s: &SketchState, cs: &[Constraint]) -> Vec<f64> {
    let k = scale_of(s); let mut r = Vec::new();
    let d = |a: usize, b: usize| -> (f64, f64) {
        ((s.pts[b].0 - s.pts[a].0) / k, (s.pts[b].1 - s.pts[a].1) / k)
    };
    for c in cs {
        match c {
            Constraint::Coincident { a, b } => { let (dx, dy) = d(*a, *b); r.push(dx); r.push(dy); }
            Constraint::Distance { a, b, d: val } => {
                let (dx, dy) = d(*a, *b); r.push((dx * dx + dy * dy).sqrt() - val / k);
            }
            Constraint::Horizontal { a, b } => r.push(d(*a, *b).1),
            Constraint::Vertical { a, b } => r.push(d(*a, *b).0),
            Constraint::Parallel { a, b, c, d: dd } => {
                let (u, v) = (d(*a, *b), d(*c, *dd)); r.push(u.0 * v.1 - u.1 * v.0);
            }
            Constraint::Perpendicular { a, b, c, d: dd } => {
                let (u, v) = (d(*a, *b), d(*c, *dd)); r.push(u.0 * v.0 + u.1 * v.1);
            }
            Constraint::EqualLength { a, b, c, d: dd } => {
                let (u, v) = (d(*a, *b), d(*c, *dd));
                r.push((u.0*u.0+u.1*u.1).sqrt() - (v.0*v.0+v.1*v.1).sqrt());
            }
            Constraint::PointAt { a, x, y } => {
                r.push((s.pts[*a].0 - x) / k); r.push((s.pts[*a].1 - y) / k);
            }
        }
    }
    r
}

fn rms(r: &[f64]) -> f64 { (r.iter().map(|x| x * x).sum::<f64>() / r.len().max(1) as f64).sqrt() }

/// 部分主元高斯消元，解 A δ = b。
pub fn solve_linear(a: &[Vec<f64>], b: &[f64]) -> Option<Vec<f64>> {
    let n = b.len();
    if a.len() < n { return None; }
    let mut m: Vec<Vec<f64>> = a.iter().take(n).enumerate().map(|(i, row)| {
        let mut v = row.clone(); v.push(b[i]); v
    }).collect();
    for col in 0..n {
        let mut piv = col;
        for row in col + 1..n { if m[row][col].abs() > m[piv][col].abs() { piv = row; } }
        if m[piv][col].abs() < 1e-12 { return None; }
        m.swap(col, piv);
        let p = m[col][col];
        for v in &mut m[col] { *v /= p; }
        for row in 0..n {
            if row == col { continue; }
            let f = m[row][col];
            for j in 0..=n { m[row][j] -= f * m[col][j]; }
        }
    }
    Some((0..n).map(|i| m[i][n]).collect())
}

/// 数值 Jacobian（m 残差 × n 变量），同时给出秩。
fn jacobian(s: &mut SketchState, cs: &[Constraint], vs: &[(usize, usize)], r0: &[f64]) -> (Vec<Vec<f64>>, usize) {
    let h = 1e-5;
    let mut j = vec![vec![0.0; vs.len()]; r0.len()];
    for (col, &v) in vs.iter().enumerate() {
        let old = get_var(s, v);
        set_var(s, v, old + h);
        let rp = residuals(s, cs);
        set_var(s, v, old);
        for i in 0..r0.len() { j[i][col] = (rp[i] - r0[i]) / h; }
    }
    let rank = rank_of(&j);
    (j, rank)
}

fn rank_of(j: &[Vec<f64>]) -> usize {
    let rows = j.len(); let cols = if rows > 0 { j[0].len() } else { 0 };
    if rows == 0 || cols == 0 { return 0; }
    let mut m = j.to_vec(); let mut rank = 0; let mut col = 0;
    while rank < rows && col < cols {
        let mut piv = rank;
        for r in rank + 1..rows { if m[r][col].abs() > m[piv][col].abs() { piv = r; } }
        if m[piv][col].abs() < 1e-9 { col += 1; continue; }
        m.swap(rank, piv);
        for r in rank + 1..rows {
            let f = m[r][col] / m[rank][col];
            for c in col..cols { m[r][c] -= f * m[rank][c]; }
        }
        rank += 1; col += 1;
    }
    rank
}

pub fn solve(s: &mut SketchState, cs: &[Constraint]) -> SolveReport {
    let vs = vars(s);
    let n = vs.len();
    if n == 0 || cs.is_empty() {
        return SolveReport { status: SolveStatus::UnderConstrained { dof: n }, rms: 0.0,
                             iterations: 0, residual_count: 0, rank: 0, dof: n };
    }
    let mut r0 = residuals(s, cs);
    let (j, rank) = jacobian(s, cs, &vs, &r0);
    let dof = n.saturating_sub(rank);
    let redundant = r0.len().saturating_sub(rank);
    let lambda = 1e-8;
    let mut iterations = 0;
    for _ in 0..60 {
        iterations += 1;
        if rms(&r0) < 1e-8 { break; }
        // A = J^T J + λI, b = -J^T r
        let mut a = vec![vec![0.0; n]; n]; let mut b = vec![0.0; n];
        for col in 0..n {
            for i in 0..r0.len() { b[col] -= j[i][col] * r0[i]; }
            for row in 0..n {
                for i in 0..r0.len() { a[col][row] += j[i][col] * j[i][row]; }
            }
            a[col][col] += lambda;
        }
        let delta = match solve_linear(&a, &b) { Some(d) => d, None => break };
        // 线搜索，避免阻尼步过冲
        let before: Vec<f64> = vs.iter().map(|&v| get_var(s, v)).collect();
        let mut best = rms(&r0); let mut best_t = 0.0;
        for t in [1.0, 0.5, 0.25, 0.125] {
            for (k, &v) in vs.iter().enumerate() { set_var(s, v, before[k] + t * delta[k]); }
            let e = rms(&residuals(s, cs));
            if e < best { best = e; best_t = t; }
        }
        if best_t == 0.0 { for (k, &v) in vs.iter().enumerate() { set_var(s, v, before[k]); } break; }
        for (k, &v) in vs.iter().enumerate() { set_var(s, v, before[k] + best_t * delta[k]); }
        r0 = residuals(s, cs);
    }
    let e = rms(&r0);
    let status = if e < 1e-6 {
        SolveStatus::Converged { dof }
    } else if redundant > 0 && dof == 0 {
        SolveStatus::OverConstrained { redundant }
    } else if dof > 0 {
        SolveStatus::UnderConstrained { dof }
    } else { SolveStatus::Failed };
    SolveReport { status, rms: e, iterations, residual_count: r0.len(), rank, dof }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn distance_and_horizontal_converge() {
        let mut s = SketchState::new(vec![(0., 0.), (30., 8.)]);
        s.fix(0);
        let cs = vec![Constraint::Distance { a: 0, b: 1, d: 50.0 },
                      Constraint::Horizontal { a: 0, b: 1 }];
        let r = solve(&mut s, &cs);
        assert_eq!(r.status, SolveStatus::Converged { dof: 0 });
        assert!((s.pts[1].0 - 50.0).abs() < 1e-3);
        assert!(s.pts[1].1.abs() < 1e-3);
    }
    #[test]
    fn detects_underconstrained() {
        let mut s = SketchState::new(vec![(0., 0.), (30., 8.)]); s.fix(0);
        let r = solve(&mut s, &[Constraint::Horizontal { a: 0, b: 1 }]);
        assert_eq!(r.dof, 1);
        assert!(matches!(r.status, SolveStatus::Converged { dof: 1 } | SolveStatus::UnderConstrained { dof: 1 }));
    }
    #[test]
    fn detects_overconstrained() {
        let mut s = SketchState::new(vec![(0., 0.), (30., 8.)]); s.fix(0);
        let r = solve(&mut s, &[
            Constraint::Distance { a: 0, b: 1, d: 50.0 },
            Constraint::PointAt { a: 1, x: 10.0, y: 10.0 },
            Constraint::Horizontal { a: 0, b: 1 },
            Constraint::Vertical { a: 0, b: 1 },
        ]);
        assert!(matches!(r.status, SolveStatus::OverConstrained { .. } | SolveStatus::Failed));
    }
}
