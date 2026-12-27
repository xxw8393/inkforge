//! loft: 多视图参数化放样（侧视舷弧/龙骨 + 俯视船宽 + U 型横剖面）→ 水密双壳 3D 船体网格与 AP203 STEP B-rep。
//!
//! 解决此前 `extrude` 只能做单轴平板拉伸的问题。放样网格严格满足：
//! - 封闭 2-流形（boundary_edges == 0 && non_manifold_edges == 0）
//! - 欧拉示性数 χ = V - E + F = 2（亏格 0 实体）
//! - 所有面片绕序朝外，有向体积 > 0，且每个 STEP `BrepFace` 为严格平面三角形。

use crate::step::{BrepFace, BrepSolid};
use crate::Mesh;
use std::collections::HashMap;

/// 船壳放样参数（单位：mm），默认与玩具救生艇工程总图 `IF-LB-001` 一致。
#[derive(Clone, Debug)]
pub struct HullSpec {
    pub name: String,
    pub length: f64,
    pub beam: f64,
    pub depth: f64,
    pub thickness: f64,
    pub stations: usize,
    pub profile_samples: usize,
}

impl Default for HullSpec {
    fn default() -> Self {
        Self {
            name: "lifeboat_hull_loft".into(),
            length: 380.0,
            beam: 148.0,
            depth: 128.0,
            thickness: 8.0,
            stations: 20,
            profile_samples: 12,
        }
    }
}

/// 拓扑健康报告：验证网格是否为真正水密封闭流形实体。
#[derive(Clone, Debug)]
pub struct TopologyReport {
    pub vertices: usize,
    pub triangles: usize,
    pub edges: usize,
    pub boundary_edges: usize,
    pub non_manifold_edges: usize,
    pub euler: isize,
    pub signed_volume: f64,
    pub watertight: bool,
}

impl TopologyReport {
    pub fn to_json(&self) -> String {
        format!(
            "{{\"vertices\":{},\"triangles\":{},\"edges\":{},\"boundary_edges\":{},\"non_manifold_edges\":{},\"euler\":{},\"signed_volume\":{:.2},\"watertight\":{}}}",
            self.vertices, self.triangles, self.edges, self.boundary_edges,
            self.non_manifold_edges, self.euler, self.signed_volume, self.watertight
        )
    }
}

/// 舷弧高度曲线（u ∈ [0, 1]，0=船尾，1=船首）。
pub fn sheer_z(spec: &HullSpec, u: f64) -> f64 {
    let d = spec.depth;
    d * (0.875 - 0.140625 * (std::f64::consts::PI * u).sin() + 0.203125 * u.powf(2.4))
}

/// 龙骨底线曲线。
pub fn keel_z(spec: &HullSpec, u: f64) -> f64 {
    let d = spec.depth;
    if u < 0.14 {
        let t = (0.14 - u) / 0.14;
        d * (0.078125 + 0.296875 * t.powf(2.1))
    } else if u > 0.78 {
        let t = (u - 0.78) / 0.22;
        d * (0.078125 + 0.80 * t.powf(2.2))
    } else {
        d * (0.046875 + 0.046875 * ((u - 0.45) * 2.0).powi(2))
    }
}

/// 半宽型线曲线（俯视图）。
pub fn half_beam(spec: &HullSpec, u: f64) -> f64 {
    let hb_max = spec.beam * 0.5;
    if u < 0.46 {
        let t = u / 0.46;
        hb_max * (0.62162 + 0.37838 * (t * std::f64::consts::FRAC_PI_2).sin())
    } else {
        let t = ((u - 0.46) / 0.54).clamp(0.0, 1.0);
        hb_max * (1.0 - t.powf(1.65)).max(0.0).sqrt()
    }
}

/// 采样船壳 U 型横剖面三维点（s ∈ [-1, 1]，wall_inset=0 为外壁，=thickness 为内壁）。
pub fn hull_point(spec: &HullSpec, u: f64, s: f64, wall_inset: f64) -> [f64; 3] {
    let x = (u - 0.5) * spec.length;
    let hb_raw = half_beam(spec, u).max(spec.thickness + 3.0);
    let hb = (hb_raw - wall_inset).max(2.0);
    let sz = sheer_z(spec, u);
    let mut kz = keel_z(spec, u) + wall_inset * 0.75;
    if kz > sz - 6.0 {
        kz = sz - 6.0;
    }
    let theta = s.abs() * std::f64::consts::FRAC_PI_2;
    let sign = if s < 0.0 { -1.0 } else { 1.0 };
    let y = sign * hb * theta.sin().powf(0.85);
    let z = kz + (sz - kz) * (1.0 - theta.cos().powf(0.92));
    [x, y, z]
}

/// 构建严格水密封闭的双壳船体放样网格（带真实壁厚 `spec.thickness`，尾/首端面封闭）。
pub fn loft_hull_mesh(spec: &HullSpec) -> Mesh {
    let nu = spec.stations.max(4);
    let ns = spec.profile_samples.max(4);
    let m = 2 * (ns + 1); // 每个站位闭合 U 壁环的顶点数：外环 0..=ns + 内环 ns..=0

    let mut vertices = Vec::with_capacity((nu + 1) * m);
    // 收尾于 u=0.985 保持极窄真实船首柱厚度，彻底杜绝零面积退化三角形与非流形奇点
    let u_max = 0.985;
    for i in 0..=nu {
        let u = (i as f64 / nu as f64) * u_max;
        // 外环：port(-1) -> keel(0) -> starboard(+1)
        for j in 0..=ns {
            let s = -1.0 + 2.0 * (j as f64 / ns as f64);
            vertices.push(hull_point(spec, u, s, 0.0));
        }
        // 内环：starboard(+1) -> inner keel(0) -> port(-1)
        for j in (0..=ns).rev() {
            let s = -1.0 + 2.0 * (j as f64 / ns as f64);
            vertices.push(hull_point(spec, u, s, spec.thickness));
        }
    }

    let mut faces: Vec<[usize; 3]> = Vec::with_capacity(nu * m * 2 + ns * 4);

    // 侧壁放样面（外环 + 右舷舷缘 + 内环 + 左舷舷缘 一体闭合）
    for i in 0..nu {
        let r0 = i * m;
        let r1 = (i + 1) * m;
        for k in 0..m {
            let kn = (k + 1) % m;
            let a = r0 + k;
            let b = r1 + k;
            let c = r1 + kn;
            let d = r0 + kn;
            faces.push([a, b, c]);
            faces.push([a, c, d]);
        }
    }

    // 船尾端面封口（i = 0）：连接外环 j 与对应内环 (m - 1 - j)
    for j in 0..ns {
        let o0 = j;
        let o1 = j + 1;
        let i1 = m - 1 - (j + 1);
        let i0 = m - 1 - j;
        faces.push([o0, o1, i1]);
        faces.push([o0, i1, i0]);
    }

    // 船首端面封口（i = nu）：与船尾反向绕序
    let base = nu * m;
    for j in 0..ns {
        let o0 = base + j;
        let o1 = base + j + 1;
        let i1 = base + m - 1 - (j + 1);
        let i0 = base + m - 1 - j;
        faces.push([o0, i1, o1]);
        faces.push([o0, i0, i1]);
    }

    let mut mesh = Mesh { vertices, faces };
    // 统一外法向：若整体有向体积为负，翻转全部三角形绕序
    if mesh.signed_volume() < 0.0 {
        for f in &mut mesh.faces {
            f.swap(1, 2);
        }
    }
    mesh
}

/// 校核网格拓扑健康：水密性、非流形边、有向边成对抵消、欧拉示性数。
pub fn topology_check(mesh: &Mesh) -> TopologyReport {
    let mut undir: HashMap<(usize, usize), usize> = HashMap::new();
    let mut dir_ok = true;
    let mut dir_edges: HashMap<(usize, usize), usize> = HashMap::new();
    for &f in &mesh.faces {
        for (a, b) in [(f[0], f[1]), (f[1], f[2]), (f[2], f[0])] {
            let key = if a < b { (a, b) } else { (b, a) };
            *undir.entry(key).or_insert(0) += 1;
            *dir_edges.entry((a, b)).or_insert(0) += 1;
        }
    }
    let mut boundary_edges = 0usize;
    let mut non_manifold_edges = 0usize;
    for (&(a, b), &cnt) in &undir {
        if cnt == 1 {
            boundary_edges += 1;
        } else if cnt > 2 {
            non_manifold_edges += 1;
        } else {
            let fwd = dir_edges.get(&(a, b)).copied().unwrap_or(0);
            let rev = dir_edges.get(&(b, a)).copied().unwrap_or(0);
            if fwd != 1 || rev != 1 {
                dir_ok = false;
            }
        }
    }
    let v = mesh.vertices.len();
    let f = mesh.faces.len();
    let e = undir.len();
    let euler = v as isize - e as isize + f as isize;
    let signed_volume = mesh.signed_volume();
    let watertight = boundary_edges == 0 && non_manifold_edges == 0 && dir_ok && euler == 2 && signed_volume > 0.0;
    TopologyReport {
        vertices: v,
        triangles: f,
        edges: e,
        boundary_edges,
        non_manifold_edges,
        euler,
        signed_volume,
        watertight,
    }
}

/// 将水密放样网格转为严格平面三角形组成的 `BrepSolid`，供 STEP AP203 导出与回读核验。
pub fn mesh_to_brep(mesh: &Mesh, name: &str) -> BrepSolid {
    let faces = mesh
        .faces
        .iter()
        .map(|&f| BrepFace {
            loop_pts: vec![mesh.vertices[f[0]], mesh.vertices[f[1]], mesh.vertices[f[2]]],
        })
        .collect();
    BrepSolid {
        faces,
        name: name.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::step::{to_step, verify_roundtrip};

    #[test]
    fn lofted_hull_is_watertight_manifold_and_step_roundtrips() {
        let spec = HullSpec {
            stations: 14,
            profile_samples: 8,
            ..HullSpec::default()
        };
        let mesh = loft_hull_mesh(&spec);
        let topo = topology_check(&mesh);
        assert!(topo.watertight, "船壳放样必须水密且一致朝外: {:?}", topo);
        assert_eq!(topo.boundary_edges, 0);
        assert_eq!(topo.non_manifold_edges, 0);
        assert_eq!(topo.euler, 2);
        assert!(topo.signed_volume > 100_000.0, "双壳船体体积应为真实 mm³ 量级: {}", topo.signed_volume);

        let brep = mesh_to_brep(&mesh, &spec.name);
        let step_text = to_step(&brep);
        let rep = verify_roundtrip(&step_text, brep.volume(), brep.faces.len());
        assert_eq!(rep.status, crate::step::VerifyStatus::Pass, "STEP 回读校验应通过: {:?}", rep);
        assert!(rep.relative_error < 1e-6, "STEP 体积相对误差过大: {:?}", rep);
    }
}
