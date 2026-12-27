//! tri_sphere：全部由三角形拼成的球面（icosphere 细分网格）。
//! 二十面体递归细分 → 单位球归一化 → 旋转 → 正交投影 → 背面剔除 → 逐面 Lambert 填充。
//! 这是渲染层的确定性几何生成，不经过任何模型；可由 MCP 工具或命令批次驱动。

use tiny_skia::*;

#[derive(Clone, Debug)]
pub struct SphereOptions {
    pub size: u32,
    pub subdivisions: u32,
    pub background: [u8; 3],
    pub shade_dark: [u8; 3],
    pub shade_light: [u8; 3],
    pub edge: [u8; 3],
}

impl Default for SphereOptions {
    fn default() -> Self {
        SphereOptions {
            size: 720, subdivisions: 2,
            background: [16, 20, 32], shade_dark: [30, 58, 95],
            shade_light: [255, 214, 140], edge: [12, 16, 28],
        }
    }
}

type V = [f64; 3];
fn norm(v: V) -> V {
    let l = (v[0]*v[0] + v[1]*v[1] + v[2]*v[2]).sqrt().max(1e-12);
    [v[0]/l, v[1]/l, v[2]/l]
}
fn mid(a: V, b: V) -> V { norm([(a[0]+b[0])/2.0, (a[1]+b[1])/2.0, (a[2]+b[2])/2.0]) }
fn sub(a: V, b: V) -> V { [a[0]-b[0], a[1]-b[1], a[2]-b[2]] }
fn cross(a: V, b: V) -> V { [a[1]*b[2]-a[2]*b[1], a[2]*b[0]-a[0]*b[2], a[0]*b[1]-a[1]*b[0]] }
fn dot(a: V, b: V) -> f64 { a[0]*b[0] + a[1]*b[1] + a[2]*b[2] }

/// 生成 icosphere 三角形列表（单位球面，外向绕序）。
pub fn icosphere(subdivisions: u32) -> Vec<[V; 3]> {
    let p = (1.0 + 5f64.sqrt()) / 2.0;
    let raw: [V; 12] = [
        [-1., p, 0.], [1., p, 0.], [-1., -p, 0.], [1., -p, 0.],
        [0., -1., p], [0., 1., p], [0., -1., -p], [0., 1., -p],
        [p, 0., -1.], [p, 0., 1.], [-p, 0., -1.], [-p, 0., 1.],
    ];
    let vs: Vec<V> = raw.iter().map(|v| norm(*v)).collect();
    let idx: [[usize; 3]; 20] = [
        [0,11,5],[0,5,1],[0,1,7],[0,7,10],[0,10,11],
        [1,5,9],[5,11,4],[11,10,2],[10,7,6],[7,1,8],
        [3,9,4],[3,4,2],[3,2,6],[3,6,8],[3,8,9],
        [4,9,5],[2,4,11],[6,2,10],[8,6,7],[9,8,1],
    ];
    let mut faces: Vec<[V; 3]> = idx.iter()
        .map(|f| [vs[f[0]], vs[f[1]], vs[f[2]]]).collect();
    for _ in 0..subdivisions.min(4) {
        let mut next = Vec::with_capacity(faces.len() * 4);
        for [a, b, c] in faces {
            let (ab, bc, ca) = (mid(a, b), mid(b, c), mid(c, a));
            next.push([a, ab, ca]); next.push([ab, b, bc]);
            next.push([ca, bc, c]); next.push([ab, bc, ca]);
        }
        faces = next;
    }
    faces
}

/// 旋转：先绕 Y 后绕 X，让三角面分布更自然。
pub fn rotate(v: V, ry: f64, rx: f64) -> V {
    let (cy, sy) = (ry.cos(), ry.sin());
    let x = cy*v[0] + sy*v[2]; let z = -sy*v[0] + cy*v[2]; let y = v[1];
    let (cx, sx) = (rx.cos(), rx.sin());
    [x, cx*y - sx*z, sx*y + cx*z]
}

/// 渲染成 RGBA PNG 字节流。返回 (png, 可见三角形数, 总三角形数)。
pub fn render_png(opts: &SphereOptions) -> Result<(Vec<u8>, usize, usize), String> {
    let faces = icosphere(opts.subdivisions);
    let total = faces.len();
    let (ry, rx) = (0.55f64, -0.38f64);
    let mut vis: Vec<([V; 3], f64)> = Vec::new();
    let light = norm([-0.45, -0.65, 1.0]);
    for f in faces {
        let g = [rotate(f[0], ry, rx), rotate(f[1], ry, rx), rotate(f[2], ry, rx)];
        let n = norm(cross(sub(g[1], g[0]), sub(g[2], g[0])));
        if n[2] <= 0.0 { continue; } // 背面剔除：相机在 +z
        let it = dot(n, light).max(0.0).powf(0.85);
        vis.push((g, it));
    }
    // 远面先画，近面后画（画家算法，凸球上背面已剔除，顺序影响很小但保持稳定）
    vis.sort_by(|a, b| {
        let za = (a.0[0][2] + a.0[1][2] + a.0[2][2]) / 3.0;
        let zb = (b.0[0][2] + b.0[1][2] + b.0[2][2]) / 3.0;
        za.partial_cmp(&zb).unwrap()
    });
    let mut pm = Pixmap::new(opts.size, opts.size).ok_or("Pixmap 创建失败")?;
    pm.fill(Color::from_rgba8(opts.background[0], opts.background[1], opts.background[2], 255));
    let c = opts.size as f64 / 2.0;
    let r = opts.size as f64 * 0.42;
    let proj = |v: V| -> (f32, f32) { (c as f32 + (v[0]*r) as f32, c as f32 - (v[1]*r) as f32) };
    let mix = |t: f64, a: [u8;3], b: [u8;3]| -> [u8;3] {
        [ (a[0] as f64 + (b[0] as f64 - a[0] as f64)*t) as u8,
          (a[1] as f64 + (b[1] as f64 - a[1] as f64)*t) as u8,
          (a[2] as f64 + (b[2] as f64 - a[2] as f64)*t) as u8 ]
    };
    for (g, it) in &vis {
        let mut pb = PathBuilder::new();
        let p0 = proj(g[0]); pb.move_to(p0.0, p0.1);
        let p1 = proj(g[1]); pb.line_to(p1.0, p1.1);
        let p2 = proj(g[2]); pb.line_to(p2.0, p2.1);
        pb.close();
        let path = match pb.finish() { Some(p) => p, None => continue };
        let col = mix(*it, opts.shade_dark, opts.shade_light);
        let mut paint = Paint::default();
        paint.set_color(Color::from_rgba8(col[0], col[1], col[2], 255));
        paint.anti_alias = true;
        pm.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
        let mut edge = Paint::default();
        edge.set_color(Color::from_rgba8(opts.edge[0], opts.edge[1], opts.edge[2], 255));
        edge.anti_alias = true;
        pm.stroke_path(&path, &edge, &Stroke { width: 0.7, ..Stroke::default() },
                       Transform::identity(), None);
    }
    Ok((pm.encode_png().map_err(|e| format!("{:?}", e))?, vis.len(), total))
}

/// 导出为 Scene 命令批次（add_object triangle）：让"三角形拼成的球面"也能走可控软件链路。
/// 返回 JSON 文本；subdivisions=1 时 80 面，在 256 条命令上限内。
pub fn to_command_batch(subdivisions: u32, w: f64, h: f64) -> String {
    let faces = icosphere(subdivisions.min(1));
    let (ry, rx) = (0.55f64, -0.38f64);
    let light = norm([-0.45, -0.65, 1.0]);
    let c = [w / 2.0, h / 2.0]; let r = w.min(h) * 0.42;
    let mut cmds: Vec<String> = Vec::new();
    cmds.push(r#"{"op":"layer","action":"add","name":"三角球面"}"#.into());
    for f in faces {
        let g = [rotate(f[0], ry, rx), rotate(f[1], ry, rx), rotate(f[2], ry, rx)];
        let n = norm(cross(sub(g[1], g[0]), sub(g[2], g[0])));
        if n[2] <= 0.0 { continue; }
        let _ = light;
        let pts: Vec<[f64; 2]> = g.iter().map(|v| [c[0] + v[0]*r, c[1] - v[1]*r]).collect();
        cmds.push(format!(r#"{{"op":"add_object","shape":"triangle","vertices":[[{:.2},{:.2}],[{:.2},{:.2}],[{:.2},{:.2}]],"layer":"三角球面","origin":"user_specified","confidence":1.0,"locked":true,"explanation":"icosphere 细分三角面（背面已剔除）"}}"#,
            pts[0][0], pts[0][1], pts[1][0], pts[1][1], pts[2][0], pts[2][1]));
    }
    format!(r#"{{"request_id":"tri-sphere","revision":0,"commands":[{}]}}"#, cmds.join(","))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn icosphere_counts_and_unit_length() {
        assert_eq!(icosphere(0).len(), 20);
        assert_eq!(icosphere(1).len(), 80);
        assert_eq!(icosphere(2).len(), 320);
        for f in icosphere(2) { for v in f {
            assert!((dot(v, v) - 1.0).abs() < 1e-9);
        }}
    }
    #[test]
    fn renders_valid_png() {
        let (png, vis, total) = render_png(&SphereOptions { size: 128, subdivisions: 1, ..Default::default() }).unwrap();
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert!(vis > 0 && vis < total);
    }
    #[test]
    fn command_batch_within_limit() {
        let s = to_command_batch(1, 400.0, 400.0);
        assert!(s.contains("\"shape\":\"triangle\""));
        assert!(s.matches("\"op\":\"add_object\"").count() < 256);
    }
}
