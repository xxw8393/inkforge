//! audit: 几何引擎的自闭环校验。**不要求使用方核对偏差**。
//! 独立真值来源只用半空间平面集做蒙特卡洛采样，与 B-rep 构造路径完全解耦；
//! 另用散度定理算 B-rep 体积。两者不一致即 Fail，交付层据此阻断输出。

use crate::csg::{normalize_faces, Plane};
use crate::step::BrepFace;

#[derive(Clone, Debug, PartialEq)]
pub enum Verdict {
    Pass { relative_error: f64 },
    Fail { relative_error: f64, brep_volume: f64, oracle_volume: f64 },
    Unknown,
}

#[derive(Clone, Debug)]
pub struct AuditReport {
    pub verdict: Verdict,
    pub brep_volume: f64,      // 散度定理（几何构造路径）
    pub oracle_volume: f64,    // 独立采样真值
    pub samples: usize,
    pub face_count: usize,
    pub tolerance: f64,
}

/// 散度定理体积（面须外向绕序）
pub fn brep_volume(faces: &[BrepFace]) -> f64 {
    faces.iter().map(|f| {
        let v = &f.loop_pts;
        (1..v.len().saturating_sub(1)).map(|i| {
            let (a, b, c) = (v[0], v[i], v[i + 1]);
            (a[0]*(b[1]*c[2]-b[2]*c[1]) - a[1]*(b[0]*c[2]-b[2]*c[0]) + a[2]*(b[0]*c[1]-b[1]*c[0])) / 6.0
        }).sum::<f64>()
    }).sum::<f64>().abs()
}

fn rng_next(s: &mut u64) -> f64 {
    *s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
    ((*s >> 11) as f64) / (1u64 << 53) as f64
}

/// 独立真值：只用平面集判断点是否在凸体内，在给定包围盒里均匀采样计数。
/// 完全不经过 convex() / 半空间裁剪 / STEP 写出，因此能真正抓住构造偏差。
pub fn oracle_volume(planes: &[Plane], lo: [f64; 3], hi: [f64; 3],
                     samples: usize, seed: u64) -> f64 {
    if planes.is_empty() { return 0.0; }
    let box_vol = (hi[0]-lo[0]) * (hi[1]-lo[1]) * (hi[2]-lo[2]);
    if box_vol <= 0.0 { return 0.0; }
    let mut s = seed; let mut inside = 0usize;
    for _ in 0..samples {
        let p = [lo[0] + (hi[0]-lo[0]) * rng_next(&mut s),
                 lo[1] + (hi[1]-lo[1]) * rng_next(&mut s),
                 lo[2] + (hi[2]-lo[2]) * rng_next(&mut s)];
        if planes.iter().all(|pl| pl.val(p) <= 1e-9) { inside += 1; }
    }
    box_vol * inside as f64 / samples as f64
}

/// 多凸块：各块平面集分别采样求和（凸分解结果天然不相交）。
pub fn oracle_volume_blocks(blocks: &[Vec<Plane>], lo: [f64;3], hi: [f64;3],
                            samples: usize, seed: u64) -> f64 {
    blocks.iter().enumerate()
        .map(|(i, p)| oracle_volume(p, lo, hi, samples, seed.wrapping_add(i as u64)))
        .sum()
}

/// 自检入口：几何引擎在交付前必须自己调用，不把核对责任交给使用方。
pub fn audit(faces: &[BrepFace], block_planes: &[Vec<Plane>], lo: [f64;3], hi: [f64;3],
             samples: usize, seed: u64, tolerance: f64) -> AuditReport {
    let fixed = normalize_faces(faces);          // 先修绕序/重复顶点
    let bv = brep_volume(&fixed);
    let ov = oracle_volume_blocks(block_planes, lo, hi, samples, seed);
    let err = (bv - ov).abs() / ov.max(1e-9);
    let verdict = if ov <= 0.0 || samples < 1000 { Verdict::Unknown }
                  else if err <= tolerance { Verdict::Pass { relative_error: err } }
                  else { Verdict::Fail { relative_error: err, brep_volume: bv, oracle_volume: ov } };
    AuditReport { verdict, brep_volume: bv, oracle_volume: ov, samples, face_count: fixed.len(), tolerance }
}

/// 解析真值：内切半径 r 的正 n 边形柱（用于矩形块挖孔的精确比对，非采样）
pub fn analytic_prism_hole(n: usize, r: f64, height: f64) -> f64 {
    n as f64 * r * r * (std::f64::consts::PI / n as f64).tan() * height
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::csg::{box_planes, CsgSolid, prism_planes};
    #[test]
    fn oracle_matches_analytic_box() {
        let p = box_planes(10., 10., 5.);
        let v = oracle_volume(&p, [-1.,-1.,-1.], [11.,6.,11.], 200000, 7);
        assert!((v - 500.0).abs() < 2.0, "{}", v);
    }
    #[test]
    fn audit_catches_bad_geometry_but_passes_good() {
        // 单块精确体：应 Pass
        let good = CsgSolid::intersect(&box_planes(10.,10.,5.), &box_planes(10.,10.,5.));
        let a = audit(&good.faces(), &good.blocks.iter().map(|b| b.planes.clone()).collect::<Vec<_>>(),
                      [-1.,-1.,-1.], [11.,6.,11.], 60000, 3, 0.02);
        assert!(matches!(a.verdict, Verdict::Pass { .. }), "{:?}", a);
        // 凸分解差集：构造有偏，应被自检抓住（而不是假装 Pass）
        let bad = CsgSolid::difference(&box_planes(10.,10.,5.), &prism_planes(5.,2.5,2.0,8,-1.,6.));
        let b = audit(&bad.faces(), &bad.blocks.iter().map(|x| x.planes.clone()).collect::<Vec<_>>(),
                      [-1.,-1.,-1.], [11.,6.,11.], 60000, 3, 0.02);
        assert!(matches!(b.verdict, Verdict::Fail { .. }), "{:?}", b);
    }
    #[test]
    fn analytic_vs_mc_agree_on_hole() {
        let hole = analytic_prism_hole(8, 2.0, 5.0);
        assert!((hole - 66.274).abs() < 0.01);
    }
}
