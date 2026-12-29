//! 关系构图求解：部件包围盒 + 线性关系 → 精确坐标。
//! 模型只声明「谁接地、谁贴谁、谁和谁同尺度」，坐标由本求解器算出；
//! 冲突与欠约束显式报告，而不是让模型去猜绝对坐标。
//!
//! 每个可动部件 4 个变量 (x0, y0, w, h)，屏幕坐标 y 向下。
//! 目标：min ½‖x − hint‖²，s.t. 等式关系 = 0、不等式关系 ≥ 0（KKT 有效集法）。

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Prop { X0, Y0, X1, Y1, Cx, Cy, W, H }

impl Prop {
    pub fn from_name(s: &str) -> Option<Prop> {
        Some(match s {
            "x0" | "left" => Prop::X0,
            "y0" | "top" => Prop::Y0,
            "x1" | "right" => Prop::X1,
            "y1" | "bottom" => Prop::Y1,
            "cx" | "center_x" => Prop::Cx,
            "cy" | "center_y" => Prop::Cy,
            "w" | "width" => Prop::W,
            "h" | "height" => Prop::H,
            _ => return None,
        })
    }
    /// 属性 = Σ coef · [x0, y0, w, h]
    fn coeffs(self) -> [f64; 4] {
        match self {
            Prop::X0 => [1.0, 0.0, 0.0, 0.0],
            Prop::Y0 => [0.0, 1.0, 0.0, 0.0],
            Prop::X1 => [1.0, 0.0, 1.0, 0.0],
            Prop::Y1 => [0.0, 1.0, 0.0, 1.0],
            Prop::Cx => [1.0, 0.0, 0.5, 0.0],
            Prop::Cy => [0.0, 1.0, 0.0, 0.5],
            Prop::W => [0.0, 0.0, 1.0, 0.0],
            Prop::H => [0.0, 0.0, 0.0, 1.0],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cmp { Eq, Ge, Le }

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Axis { X, Y }

#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub name: String,
    /// 初值 / 欠约束时的落点：[x0, y0, x1, y1]
    pub hint: [f64; 4],
    /// 已存在的对象或画布：只读参照，不参与求解
    pub fixed: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Relation {
    /// a.pa  cmp  k · b.pb + c；b 缺省时为 a.pa cmp c
    Linear { a: usize, pa: Prop, cmp: Cmp, k: f64, b: Option<(usize, Prop)>, c: f64 },
    /// a 的归一化锚点 a_at 与 b 的锚点 b_at 重合（再加 offset）
    Attach { a: usize, a_at: (f64, f64), b: usize, b_at: (f64, f64), offset: (f64, f64) },
    /// 横向间距：b 锚点 bx 相对 a 锚点 ax 的水平距离（乘 dir）落在 [lo, hi]·a.h + c 内；lo == hi 即定距
    Reach { a: usize, ax: f64, b: usize, bx: f64, dir: f64, lo: f64, hi: f64, c: f64 },
    /// a 完整落在 b 内，四边留 margin
    Inside { a: usize, b: usize, margin: f64 },
    /// w = ratio · h
    Aspect { a: usize, ratio: f64 },
    /// 沿轴等间距排列（按给定顺序）；gap 缺省时只要求间距相等
    Distribute { items: Vec<usize>, axis: Axis, gap: Option<f64> },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Tagged { pub rel: Relation, pub tag: String }

#[derive(Clone, Debug, PartialEq)]
pub struct LayoutReport {
    /// 每个部件求解后的 [x0, y0, x1, y1]
    pub boxes: Vec<[f64; 4]>,
    /// 无法同时满足的关系（tag），非空即应拒绝
    pub conflicts: Vec<String>,
    /// 未被关系完全确定、按 hint 落点的分量（如 "驴头.x0"）
    pub free: Vec<String>,
    pub iterations: usize,
}

impl LayoutReport {
    pub fn ok(&self) -> bool { self.conflicts.is_empty() }
}

/// 尺寸偏离 hint 的代价是平移的 SIZE_WEIGHT 倍：欠约束时优先平移，不拉伸部件。
const SIZE_WEIGHT: f64 = 1e4;
const REG: f64 = 1e-10;
const TOL: f64 = 1e-2;
const MAX_ITERS: usize = 200;
const COMPONENTS: [&str; 4] = ["x0", "y0", "w", "h"];

/// value = Σ coef · x[var] + c；ge=false 要求 value = 0，ge=true 要求 value ≥ 0
struct Row { terms: Vec<(usize, f64)>, c: f64, ge: bool, tag: String }

struct Lin { terms: Vec<(usize, f64)>, c: f64 }

impl Lin {
    fn zero() -> Lin { Lin { terms: Vec::new(), c: 0.0 } }
    fn add(mut self, other: Lin, k: f64) -> Lin {
        for (v, a) in other.terms { self.terms.push((v, a * k)); }
        self.c += other.c * k;
        self
    }
    fn plus(mut self, c: f64) -> Lin { self.c += c; self }
}

struct Model<'a> { parts: &'a [Part], base: Vec<Option<usize>> }

impl Model<'_> {
    /// 部件分量 [x0, y0, w, h] 的线性组合
    fn comb(&self, p: usize, coef: [f64; 4]) -> Lin {
        let mut l = Lin::zero();
        match self.base[p] {
            Some(b) => for (i, &k) in coef.iter().enumerate() { if k != 0.0 { l.terms.push((b + i, k)); } },
            None => {
                let h = self.parts[p].hint;
                let v = [h[0], h[1], h[2] - h[0], h[3] - h[1]];
                l.c = (0..4).map(|i| coef[i] * v[i]).sum();
            }
        }
        l
    }
    fn prop(&self, p: usize, pr: Prop) -> Lin { self.comb(p, pr.coeffs()) }
    fn anchor(&self, p: usize, at: (f64, f64)) -> (Lin, Lin) {
        (self.comb(p, [1.0, 0.0, at.0, 0.0]), self.comb(p, [0.0, 1.0, 0.0, at.1]))
    }
}

fn push(rows: &mut Vec<Row>, l: Lin, ge: bool, tag: &str) {
    let mut terms: Vec<(usize, f64)> = Vec::new();
    for (v, a) in l.terms {
        match terms.iter_mut().find(|t| t.0 == v) { Some(t) => t.1 += a, None => terms.push((v, a)) }
    }
    terms.retain(|t| t.1.abs() > 1e-15);
    rows.push(Row { terms, c: l.c, ge, tag: tag.to_string() });
}

fn lower(m: &Model, rels: &[Tagged]) -> Vec<Row> {
    let mut rows = Vec::new();
    for t in rels {
        let tag = t.tag.as_str();
        match &t.rel {
            Relation::Linear { a, pa, cmp, k, b, c } => {
                let mut l = m.prop(*a, *pa).plus(-c);
                if let Some((bi, pb)) = b { l = l.add(m.prop(*bi, *pb), -k); }
                match cmp {
                    Cmp::Eq => push(&mut rows, l, false, tag),
                    Cmp::Ge => push(&mut rows, l, true, tag),
                    Cmp::Le => push(&mut rows, Lin::zero().add(l, -1.0), true, tag),
                }
            }
            Relation::Attach { a, a_at, b, b_at, offset } => {
                let (ax, ay) = m.anchor(*a, *a_at);
                let (bx, by) = m.anchor(*b, *b_at);
                push(&mut rows, ax.add(bx, -1.0).plus(-offset.0), false, tag);
                push(&mut rows, ay.add(by, -1.0).plus(-offset.1), false, tag);
            }
            Relation::Reach { a, ax, b, bx, dir, lo, hi, c } => {
                let span = || Lin::zero().add(m.anchor(*b, (*bx, 0.0)).0, *dir).add(m.anchor(*a, (*ax, 0.0)).0, -dir).plus(-c);
                if lo == hi { push(&mut rows, span().add(m.prop(*a, Prop::H), -lo), false, tag); }
                else {
                    push(&mut rows, span().add(m.prop(*a, Prop::H), -lo), true, tag);
                    push(&mut rows, Lin::zero().add(span(), -1.0).add(m.prop(*a, Prop::H), *hi), true, tag);
                }
            }
            Relation::Inside { a, b, margin } => {
                for (lo, hi) in [(Prop::X0, Prop::X1), (Prop::Y0, Prop::Y1)] {
                    push(&mut rows, m.prop(*a, lo).add(m.prop(*b, lo), -1.0).plus(-margin), true, tag);
                    push(&mut rows, m.prop(*b, hi).add(m.prop(*a, hi), -1.0).plus(-margin), true, tag);
                }
            }
            Relation::Aspect { a, ratio } => {
                push(&mut rows, m.prop(*a, Prop::W).add(m.prop(*a, Prop::H), -ratio), false, tag);
            }
            Relation::Distribute { items, axis, gap } => {
                let (s, e) = match axis { Axis::X => (Prop::X0, Prop::X1), Axis::Y => (Prop::Y0, Prop::Y1) };
                let gap_of = |i: usize| m.prop(items[i + 1], s).add(m.prop(items[i], e), -1.0);
                for i in 0..items.len().saturating_sub(1) {
                    match gap {
                        Some(g) => push(&mut rows, gap_of(i).plus(-g), false, tag),
                        None if i > 0 => push(&mut rows, gap_of(i).add(gap_of(0), -1.0), false, tag),
                        None => {}
                    }
                }
            }
        }
    }
    for (p, part) in m.parts.iter().enumerate() {
        if m.base[p].is_none() { continue; }
        let tag = format!("{}.尺寸非负", part.name);
        push(&mut rows, m.prop(p, Prop::W), true, &tag);
        push(&mut rows, m.prop(p, Prop::H), true, &tag);
    }
    rows
}

fn value(r: &Row, x: &[f64]) -> f64 { r.terms.iter().map(|&(v, a)| a * x[v]).sum::<f64>() + r.c }

/// min ½ Σ wᵢ (xᵢ − hᵢ)²  s.t.  有效行 = 0：x = h + W⁻¹Aᵀy，(A W⁻¹ Aᵀ + εI) y = −(A h + c)
fn solve_active(rows: &[Row], active: &[usize], h: &[f64], winv: &[f64]) -> (Vec<f64>, Vec<f64>) {
    let m = active.len();
    let mut x = h.to_vec();
    if m == 0 { return (x, Vec::new()); }
    let mut g = vec![vec![0.0; m]; m];
    for (i, &ri) in active.iter().enumerate() {
        for (j, &rj) in active.iter().enumerate().skip(i) {
            let mut s = 0.0;
            for &(v, a) in &rows[ri].terms {
                if let Some(&(_, b)) = rows[rj].terms.iter().find(|t| t.0 == v) { s += a * b * winv[v]; }
            }
            g[i][j] = s; g[j][i] = s;
        }
        g[i][i] += REG;
    }
    let rhs: Vec<f64> = active.iter().map(|&ri| -value(&rows[ri], h)).collect();
    let y = crate::solver::solve_linear(&g, &rhs).unwrap_or_else(|| vec![0.0; m]);
    for (i, &ri) in active.iter().enumerate() {
        for &(v, a) in &rows[ri].terms { x[v] += winv[v] * a * y[i]; }
    }
    (x, y)
}

/// 有效行张成的行空间之外的变量 = 未被关系确定（落在 hint 上）。
fn undetermined(rows: &[Row], active: &[usize], n: usize) -> Vec<bool> {
    let mut a: Vec<Vec<f64>> = active.iter().map(|&ri| {
        let mut v = vec![0.0; n];
        for &(k, c) in &rows[ri].terms { v[k] += c; }
        v
    }).collect();
    let mut pivots: Vec<usize> = Vec::new();
    let mut r = 0;
    for col in 0..n {
        if r >= a.len() { break; }
        let piv = (r..a.len()).max_by(|&i, &j| a[i][col].abs().total_cmp(&a[j][col].abs())).unwrap();
        if a[piv][col].abs() < 1e-9 { continue; }
        a.swap(r, piv);
        let p = a[r][col];
        for v in &mut a[r] { *v /= p; }
        for i in 0..a.len() {
            if i == r { continue; }
            let f = a[i][col];
            if f != 0.0 { for k in 0..n { a[i][k] -= f * a[r][k]; } }
        }
        pivots.push(col);
        r += 1;
    }
    let mut free = vec![true; n];
    for (i, &pc) in pivots.iter().enumerate() {
        free[pc] = (0..n).any(|k| !pivots.contains(&k) && a[i][k].abs() > 1e-9);
    }
    free
}

/// 只校验不求解：在各部件当前盒（hint）上评估关系，返回不再成立的关系 tag。
pub fn check(parts: &[Part], rels: &[Tagged], tol: f64) -> Vec<String> {
    let fixed: Vec<Part> = parts.iter().map(|p| Part { fixed: true, ..p.clone() }).collect();
    let model = Model { parts: &fixed, base: vec![None; fixed.len()] };
    let mut broken: Vec<String> = Vec::new();
    for r in lower(&model, rels) {
        let bad = if r.ge { r.c < -tol } else { r.c.abs() > tol };
        if bad && !broken.contains(&r.tag) { broken.push(r.tag); }
    }
    broken
}

pub fn solve(parts: &[Part], rels: &[Tagged]) -> LayoutReport {
    let mut base = Vec::with_capacity(parts.len());
    let mut n = 0;
    for p in parts {
        if p.fixed { base.push(None) } else { base.push(Some(n)); n += 4; }
    }
    let model = Model { parts, base };
    let rows = lower(&model, rels);

    let mut h = vec![0.0; n];
    let mut winv = vec![1.0; n];
    for (p, part) in parts.iter().enumerate() {
        if let Some(b) = model.base[p] {
            let k = part.hint;
            h[b..b + 4].copy_from_slice(&[k[0], k[1], k[2] - k[0], k[3] - k[1]]);
            winv[b + 2] = 1.0 / SIZE_WEIGHT;
            winv[b + 3] = 1.0 / SIZE_WEIGHT;
        }
    }

    let solvable: Vec<usize> = (0..rows.len()).filter(|&i| !rows[i].terms.is_empty()).collect();
    let mut active: Vec<usize> = solvable.iter().copied()
        .filter(|&i| !rows[i].ge || value(&rows[i], &h) < -1e-9).collect();
    let mut x = h.clone();
    let mut iterations = 0;
    while iterations < MAX_ITERS {
        iterations += 1;
        let (xs, y) = solve_active(&rows, &active, &h, &winv);
        x = xs;
        let drop = active.iter().enumerate()
            .filter(|&(k, &ri)| rows[ri].ge && y[k] < -1e-9)
            .min_by(|a, b| y[a.0].total_cmp(&y[b.0])).map(|(k, _)| k);
        if let Some(k) = drop { active.remove(k); continue; }
        let add = solvable.iter().copied()
            .filter(|i| rows[*i].ge && !active.contains(i) && value(&rows[*i], &x) < -1e-7)
            .min_by(|&a, &b| value(&rows[a], &x).total_cmp(&value(&rows[b], &x)));
        match add { Some(i) => { active.push(i); active.sort_unstable(); } None => break }
    }

    let mut conflicts: Vec<String> = Vec::new();
    for r in &rows {
        let v = value(r, &x);
        let bad = if r.ge { v < -TOL } else { v.abs() > TOL };
        if bad && !conflicts.contains(&r.tag) { conflicts.push(r.tag.clone()); }
    }

    let und = undetermined(&rows, &active, n);
    let mut free = Vec::new();
    let mut boxes = Vec::with_capacity(parts.len());
    for (p, part) in parts.iter().enumerate() {
        match model.base[p] {
            Some(b) => {
                for i in 0..4 { if und[b + i] { free.push(format!("{}.{}", part.name, COMPONENTS[i])); } }
                boxes.push([x[b], x[b + 1], x[b] + x[b + 2], x[b + 1] + x[b + 3]]);
            }
            None => boxes.push(part.hint),
        }
    }
    LayoutReport { boxes, conflicts, free, iterations }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(name: &str, hint: [f64; 4]) -> Part { Part { name: name.into(), hint, fixed: false } }
    fn fixed(name: &str, b: [f64; 4]) -> Part { Part { name: name.into(), hint: b, fixed: true } }
    fn t(rel: Relation, tag: &str) -> Tagged { Tagged { rel, tag: tag.into() } }
    fn set(a: usize, pa: Prop, c: f64) -> Relation { Relation::Linear { a, pa, cmp: Cmp::Eq, k: 0.0, b: None, c } }
    fn rel(a: usize, pa: Prop, cmp: Cmp, b: usize, pb: Prop, c: f64) -> Relation {
        Relation::Linear { a, pa, cmp, k: 1.0, b: Some((b, pb)), c }
    }
    fn close(a: f64, b: f64) -> bool { (a - b).abs() < 1e-3 }

    #[test]
    fn grounding_and_relative_scale_are_solved_not_guessed() {
        // 地面固定；人站在地面上、身高为驴身的 1.5 倍；驴身也接地、在人右侧 40 处
        let parts = vec![
            fixed("地面", [0.0, 500.0, 960.0, 500.0]),
            part("驴身", [500.0, 300.0, 700.0, 420.0]),
            part("人", [100.0, 100.0, 160.0, 300.0]),
        ];
        let rels = vec![
            t(set(1, Prop::W, 200.0), "驴身.w"),
            t(set(1, Prop::H, 120.0), "驴身.h"),
            t(rel(1, Prop::Y1, Cmp::Eq, 0, Prop::Y0, 0.0), "驴身 on 地面"),
            t(rel(2, Prop::Y1, Cmp::Eq, 0, Prop::Y0, 0.0), "人 on 地面"),
            t(Relation::Linear { a: 2, pa: Prop::H, cmp: Cmp::Eq, k: 1.5, b: Some((1, Prop::H)), c: 0.0 }, "人.h=1.5驴身.h"),
            t(Relation::Aspect { a: 2, ratio: 0.4 }, "人.aspect"),
            t(rel(1, Prop::X0, Cmp::Eq, 2, Prop::X1, 40.0), "驴身 right_of 人"),
            t(set(2, Prop::X0, 200.0), "人.x0"),
        ];
        let r = solve(&parts, &rels);
        assert!(r.ok(), "{:?}", r.conflicts);
        let [hx0, hy0, hx1, hy1] = r.boxes[2];
        assert!(close(hy1, 500.0) && close(hy1 - hy0, 180.0), "人接地且高 180：{:?}", r.boxes[2]);
        assert!(close(hx0, 200.0) && close(hx1 - hx0, 72.0));
        let [dx0, _, _, dy1] = r.boxes[1];
        assert!(close(dy1, 500.0) && close(dx0, hx1 + 40.0));
        assert_eq!(r.boxes[0], [0.0, 500.0, 960.0, 500.0], "固定参照不动");
        assert!(r.free.is_empty(), "全约束：{:?}", r.free);
    }

    #[test]
    fn attach_anchors_coincide() {
        // 头的左中点贴在身体右上 20% 高处
        let parts = vec![fixed("身", [100.0, 100.0, 300.0, 200.0]), part("头", [0.0, 0.0, 60.0, 50.0])];
        let rels = vec![
            t(set(1, Prop::W, 60.0), "头.w"), t(set(1, Prop::H, 50.0), "头.h"),
            t(Relation::Attach { a: 1, a_at: (0.0, 0.5), b: 0, b_at: (1.0, 0.2), offset: (-10.0, 0.0) }, "头 attach 身"),
        ];
        let r = solve(&parts, &rels);
        assert!(r.ok());
        assert!(close(r.boxes[1][0], 290.0) && close(r.boxes[1][1], 95.0), "{:?}", r.boxes[1]);
    }

    #[test]
    fn inequalities_only_bind_when_needed() {
        // 云的 hint 一半在画布外：inside 把它推回来；hint 在画布内的太阳保持原位
        let parts = vec![
            fixed("canvas", [0.0, 0.0, 960.0, 640.0]),
            part("云", [900.0, 40.0, 1060.0, 100.0]),
            part("太阳", [100.0, 50.0, 180.0, 130.0]),
        ];
        let rels = vec![
            t(Relation::Inside { a: 1, b: 0, margin: 20.0 }, "云 inside canvas"),
            t(Relation::Inside { a: 2, b: 0, margin: 20.0 }, "太阳 inside canvas"),
            t(set(1, Prop::W, 160.0), "云.w"),
        ];
        let r = solve(&parts, &rels);
        assert!(r.ok(), "{:?}", r.conflicts);
        assert!(close(r.boxes[1][2], 940.0) && close(r.boxes[1][0], 780.0), "云被推回画布：{:?}", r.boxes[1]);
        assert_eq!(r.boxes[2], [100.0, 50.0, 180.0, 130.0], "未触边的不等式不得改动原位");
    }

    #[test]
    fn conflicts_are_reported_by_tag() {
        let parts = vec![part("箱", [0.0, 0.0, 10.0, 10.0])];
        let rels = vec![t(set(0, Prop::W, 100.0), "箱.w=100"), t(set(0, Prop::W, 50.0), "箱.w=50")];
        let r = solve(&parts, &rels);
        assert!(!r.ok());
        assert!(r.conflicts.iter().any(|c| c.contains("箱.w")), "{:?}", r.conflicts);
    }

    #[test]
    fn inequality_against_equality_conflict_is_reported() {
        let parts = vec![fixed("canvas", [0.0, 0.0, 100.0, 100.0]), part("大", [0.0, 0.0, 10.0, 10.0])];
        let rels = vec![
            t(set(1, Prop::W, 300.0), "大.w=300"),
            t(Relation::Inside { a: 1, b: 0, margin: 0.0 }, "大 inside canvas"),
        ];
        let r = solve(&parts, &rels);
        assert!(!r.ok(), "300 宽放不进 100 宽画布");
    }

    #[test]
    fn underconstrained_axes_are_listed() {
        let parts = vec![part("树", [10.0, 20.0, 50.0, 120.0])];
        let rels = vec![t(set(0, Prop::Y1, 500.0), "树 bottom")];
        let r = solve(&parts, &rels);
        assert!(r.ok());
        assert!(close(r.boxes[0][3], 500.0));
        assert!(close(r.boxes[0][0], 10.0) && close(r.boxes[0][2], 50.0), "x/w 保持 hint：{:?}", r.boxes[0]);
        assert!(r.free.contains(&"树.x0".to_string()) && r.free.contains(&"树.w".to_string()), "{:?}", r.free);
        assert!(!r.free.contains(&"树.y0".to_string()) || r.free.contains(&"树.h".to_string()));
    }

    #[test]
    fn distribute_equalizes_gaps() {
        let parts = vec![
            part("a", [0.0, 0.0, 20.0, 20.0]), part("b", [30.0, 0.0, 50.0, 20.0]), part("c", [200.0, 0.0, 220.0, 20.0]),
        ];
        let rels = vec![
            t(set(0, Prop::X0, 0.0), "a.x0"), t(set(2, Prop::X1, 300.0), "c.x1"),
            t(set(0, Prop::W, 20.0), "a.w"), t(set(1, Prop::W, 20.0), "b.w"), t(set(2, Prop::W, 20.0), "c.w"),
            t(Relation::Distribute { items: vec![0, 1, 2], axis: Axis::X, gap: None }, "distribute"),
        ];
        let r = solve(&parts, &rels);
        assert!(r.ok(), "{:?}", r.conflicts);
        let g1 = r.boxes[1][0] - r.boxes[0][2];
        let g2 = r.boxes[2][0] - r.boxes[1][2];
        assert!(close(g1, g2) && close(g1, 120.0), "g1={} g2={}", g1, g2);
    }

    #[test]
    fn check_reports_only_broken_relations() {
        let parts = vec![fixed("地面", [0.0, 500.0, 960.0, 500.0]), part("驴", [100.0, 380.0, 300.0, 500.0])];
        let rels = vec![t(rel(1, Prop::Y1, Cmp::Eq, 0, Prop::Y0, 0.0), "驴 on 地面"),
                        t(Relation::Inside { a: 1, b: 0, margin: 0.0 }, "驴 inside 地面")];
        assert_eq!(check(&parts, &rels, 0.05), vec!["驴 inside 地面".to_string()]);
        let moved = vec![parts[0].clone(), part("驴", [100.0, 370.0, 300.0, 490.0])];
        assert!(check(&moved, &rels[..1], 0.05).contains(&"驴 on 地面".to_string()), "悬空 10 应被发现");
    }

    #[test]
    fn deterministic() {
        let parts = vec![part("a", [3.0, 4.0, 30.0, 40.0]), part("b", [100.0, 4.0, 130.0, 40.0])];
        let rels = vec![t(rel(1, Prop::H, Cmp::Eq, 0, Prop::H, 0.0), "same h"),
                        t(rel(1, Prop::X0, Cmp::Ge, 0, Prop::X1, 10.0), "b right_of a")];
        assert_eq!(solve(&parts, &rels), solve(&parts, &rels));
    }
}
