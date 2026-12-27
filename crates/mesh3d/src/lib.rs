//! mesh3d (P6-L1): 闭合 2D 轮廓挤出 → 可旋转 3D 网格 → STL/OBJ 导出 + 软件 orbit 渲染。
//! 无 GPU、无外部依赖，纯 Rust 标准库。

pub mod audit;
pub mod csg;
pub mod loft;
pub mod step;

use evidence::{write_ppm, Raster, WHITE};

#[derive(Clone, Debug)]
pub struct Mesh { pub vertices: Vec<[f64; 3]>, pub faces: Vec<[usize; 3]> }

impl Mesh {
    pub fn triangle_count(&self) -> usize { self.faces.len() }
    pub fn normal(&self, f: [usize; 3]) -> [f64; 3] {
        let (a, b, c) = (self.vertices[f[0]], self.vertices[f[1]], self.vertices[f[2]]);
        let u = [b[0]-a[0], b[1]-a[1], b[2]-a[2]];
        let v = [c[0]-a[0], c[1]-a[1], c[2]-a[2]];
        let n = [u[1]*v[2]-u[2]*v[1], u[2]*v[0]-u[0]*v[2], u[0]*v[1]-u[1]*v[0]];
        let l = (n[0]*n[0]+n[1]*n[1]+n[2]*n[2]).sqrt().max(1e-12);
        [n[0]/l, n[1]/l, n[2]/l]
    }
    /// 封闭实体的有向体积（散面/非水密时数值无意义，作为拓扑健康检查）
    pub fn signed_volume(&self) -> f64 {
        self.faces.iter().map(|&f| {
            let (a, b, c) = (self.vertices[f[0]], self.vertices[f[1]], self.vertices[f[2]]);
            (a[0]*(b[1]*c[2]-b[2]*c[1]) - a[1]*(b[0]*c[2]-b[2]*c[0]) + a[2]*(b[0]*c[1]-b[1]*c[0])) / 6.0
        }).sum()
    }
}

/// 沿 +Z 挤出闭合轮廓。顶面/底面用扇形三角化（适用于凸轮廓）。
pub fn extrude(profile: &[(f64, f64)], depth: f64) -> Mesh {
    let n = profile.len();
    let mut vertices = Vec::with_capacity(2 * n);
    for &(x, y) in profile { vertices.push([x, y, 0.0]); }
    for &(x, y) in profile { vertices.push([x, y, depth]); }
    let mut faces = Vec::new();
    // 底面（朝 -Z）与顶面（朝 +Z），按轮廓面积符号决定绕序
    let area: f64 = profile.iter().enumerate()
        .map(|(i, &(x, y))| { let (x2, y2) = profile[(i + 1) % n]; x * y2 - x2 * y })
        .sum::<f64>() / 2.0;
    for i in 1..n - 1 {
        if area >= 0.0 {
            faces.push([0, i + 1, i]); faces.push([n, n + i, n + i + 1]);
        } else {
            faces.push([0, i, i + 1]); faces.push([n, n + i + 1, n + i]);
        }
    }
    // 侧面
    for i in 0..n {
        let j = (i + 1) % n;
        if area >= 0.0 {
            faces.push([i, j, n + j]); faces.push([i, n + j, n + i]);
        } else {
            faces.push([i, n + j, j]); faces.push([i, n + i, n + j]);
        }
    }
    Mesh { vertices, faces }
}

pub fn stl_ascii(m: &Mesh, name: &str) -> String {
    let mut s = format!("solid {}\n", name);
    for &f in &m.faces {
        let n = m.normal(f);
        s.push_str(&format!("  facet normal {:.6} {:.6} {:.6}\n    outer loop\n", n[0], n[1], n[2]));
        for i in f {
            let v = m.vertices[i];
            s.push_str(&format!("      vertex {:.6} {:.6} {:.6}\n", v[0], v[1], v[2]));
        }
        s.push_str("    endloop\n  endfacet\n");
    }
    s.push_str(&format!("endsolid {}\n", name));
    s
}

pub fn obj(m: &Mesh) -> String {
    let mut s = String::from("# inkforge extruded mesh\n");
    for v in &m.vertices { s.push_str(&format!("v {:.6} {:.6} {:.6}\n", v[0], v[1], v[2])); }
    for f in &m.faces { s.push_str(&format!("f {} {} {}\n", f[0] + 1, f[1] + 1, f[2] + 1)); }
    s
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 { a[0]*b[0] + a[1]*b[1] + a[2]*b[2] }
fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] { [a[0]-b[0], a[1]-b[1], a[2]-b[2]] }
fn norm(a: [f64; 3]) -> [f64; 3] {
    let l = dot(a, a).sqrt().max(1e-12); [a[0]/l, a[1]/l, a[2]/l]
}

/// 正交相机 + z-buffer + Lambert 打光的 orbit 渲染。
/// azimuth/elevation 单位为弧度；输出 RGB 栅格，可直接写 PPM。
pub fn orbit(m: &Mesh, w: usize, h: usize, azimuth: f64, elevation: f64) -> Raster {
    let mut r = Raster::new(w, h);
    if m.vertices.is_empty() { return r; }
    let mut lo = [f64::MAX; 3]; let mut hi = [f64::MIN; 3];
    for v in &m.vertices { for k in 0..3 { lo[k] = lo[k].min(v[k]); hi[k] = hi[k].max(v[k]); } }
    let center = [(lo[0]+hi[0])/2.0, (lo[1]+hi[1])/2.0, (lo[2]+hi[2])/2.0];
    let extent = ((hi[0]-lo[0]).powi(2) + (hi[1]-lo[1]).powi(2) + (hi[2]-lo[2]).powi(2)).sqrt().max(1.0);
    let scale = (w.min(h) as f64) * 0.82 / extent;
    // 相机基：forward 指向物体，right/up 构成屏幕平面
    let az = azimuth; let el = elevation;
    let forward = norm([-(el.cos() * az.cos()), -(el.cos() * az.sin()), -el.sin()]);
    let right = norm([-az.sin(), az.cos(), 0.0]);
    let up = [right[1]*forward[2]-right[2]*forward[1],
              right[2]*forward[0]-right[0]*forward[2],
              right[0]*forward[1]-right[1]*forward[0]];
    let light = norm([0.4, -0.6, 0.9]);
    let mut projected: Vec<(f64, f64, f64)> = Vec::with_capacity(m.vertices.len());
    for v in &m.vertices {
        let p = sub(*v, center);
        projected.push((w as f64 / 2.0 + dot(p, right) * scale,
                        h as f64 / 2.0 - dot(p, up) * scale,
                        dot(p, forward))); // 深度（越小越靠近相机）
    }
    let mut zbuf = vec![f64::MAX; w * h];
    for &f in &m.faces {
        let n = m.normal(f);
        let lam = 0.22 + 0.78 * dot(n, light).abs();
        let base: [f64; 3] = [86.0, 132.0, 205.0];
        let col = [(base[0]*lam).min(255.0) as u8, (base[1]*lam).min(255.0) as u8, (base[2]*lam).min(255.0) as u8];
        let (a, b, c) = (projected[f[0]], projected[f[1]], projected[f[2]]);
        let minx = (a.0.min(b.0).min(c.0).floor() as isize).max(0) as usize;
        let maxx = (a.0.max(b.0).max(c.0).ceil() as isize).min(w as isize - 1).max(0) as usize;
        let miny = (a.1.min(b.1).min(c.1).floor() as isize).max(0) as usize;
        let maxy = (a.1.max(b.1).max(c.1).ceil() as isize).min(h as isize - 1).max(0) as usize;
        let den = (b.1-c.1)*(a.0-c.0) + (c.0-b.0)*(a.1-c.1);
        if den.abs() < 1e-9 { continue; }
        for y in miny..=maxy {
            for x in minx..=maxx {
                let px = x as f64 + 0.5; let py = y as f64 + 0.5;
                let l0 = ((b.1-c.1)*(px-c.0) + (c.0-b.0)*(py-c.1)) / den;
                let l1 = ((c.1-a.1)*(px-c.0) + (a.0-c.0)*(py-c.1)) / den;
                let l2 = 1.0 - l0 - l1;
                if l0 < -1e-6 || l1 < -1e-6 || l2 < -1e-6 { continue; }
                let z = l0*a.2 + l1*b.2 + l2*c.2;
                let i = y*w + x;
                if z < zbuf[i] { zbuf[i] = z; r.set(x, y, col); }
            }
        }
    }
    // 背景渐变，让轮廓更清楚
    for y in 0..h { for x in 0..w {
        let i = y*w + x;
        if r.px[i] == WHITE {
            let t = y as f64 / h as f64;
            r.px[i] = [(238.0 - 18.0*t) as u8, (242.0 - 22.0*t) as u8, (248.0 - 26.0*t) as u8];
        }
    }}
    r
}

pub fn write_orbit(m: &Mesh, path: &str, w: usize, h: usize, az: f64, el: f64) -> std::io::Result<()> {
    write_ppm(&orbit(m, w, h, az, el), path)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn extrude_square_is_closed_solid() {
        let m = extrude(&[(0., 0.), (10., 0.), (10., 10.), (0., 10.)], 5.0);
        assert_eq!(m.vertices.len(), 8);
        assert_eq!(m.triangle_count(), 12); // 2+2 顶底 + 8 侧面
        assert!((m.signed_volume().abs() - 500.0).abs() < 1e-6);
        assert!(stl_ascii(&m, "box").contains("facet normal"));
        assert!(obj(&m).contains("f 1 2"));
    }
    #[test]
    fn orbit_renders_nonempty() {
        let m = extrude(&[(0., 0.), (10., 0.), (10., 10.), (0., 10.)], 5.0);
        let r = orbit(&m, 96, 96, 0.7, 0.5);
        let non_bg = r.px.iter().filter(|c| c[2] < 230 && c[0] < 220).count();
        assert!(non_bg > 500, "3D 物体应占据可见像素");
        let r2 = orbit(&m, 96, 96, 1.9, 0.5);
        assert_ne!(r.px, r2.px, "换视角画面应变化");
    }
}
