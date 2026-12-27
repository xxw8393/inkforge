//! STEP AP203 精确实体写出（解析平面 B-rep）+ 导出后读回核对体积与拓扑的五级校验。
//! 手写轻量 STEP 读写，零外部依赖；不声称覆盖完整 AP242/PMI。

use std::collections::HashMap;

#[derive(Clone, Debug)]
pub struct BrepFace { pub loop_pts: Vec<[f64; 3]> }

#[derive(Clone, Debug)]
pub struct BrepSolid { pub faces: Vec<BrepFace>, pub name: String }

impl BrepSolid {
    /// 散度定理体积，用于校验前后一致。
    pub fn volume(&self) -> f64 {
        self.faces.iter().map(|f| {
            let v = &f.loop_pts;
            if v.len() < 3 { return 0.0; }
            (1..v.len() - 1).map(|i| {
                let (a, b, c) = (v[0], v[i], v[i + 1]);
                (a[0] * (b[1] * c[2] - b[2] * c[1])
                 - a[1] * (b[0] * c[2] - b[2] * c[0])
                 + a[2] * (b[0] * c[1] - b[1] * c[0])) / 6.0
            }).sum::<f64>()
        }).sum::<f64>().abs()
    }
}

/// 闭合轮廓沿 Z 挤出成"底面 + 顶面 + n 个侧面"的解析 B-rep，而非三角网格。
pub fn solid_from_profile(profile: &[(f64, f64)], depth: f64, name: &str) -> BrepSolid {
    let n = profile.len();
    let area: f64 = profile.iter().enumerate()
        .map(|(i, &(x, y))| { let (x2, y2) = profile[(i + 1) % n]; x * y2 - x2 * y })
        .sum::<f64>() / 2.0;
    let mut bottom: Vec<[f64; 3]> = profile.iter().map(|&(x, y)| [x, y, 0.0]).collect();
    let mut top: Vec<[f64; 3]> = profile.iter().map(|&(x, y)| [x, y, depth]).collect();
    if area >= 0.0 { bottom.reverse(); } else { top.reverse(); }
    let mut faces = vec![
        BrepFace { loop_pts: bottom.clone() },
        BrepFace { loop_pts: top.clone() },
    ];
    for i in 0..n {
        let j = (i + 1) % n;
        let mut q = vec![[profile[i].0, profile[i].1, 0.0],
                        [profile[j].0, profile[j].1, 0.0],
                        [profile[j].0, profile[j].1, depth],
                        [profile[i].0, profile[i].1, depth]];
        if area < 0.0 { q.reverse(); }
        faces.push(BrepFace { loop_pts: q });
    }
    BrepSolid { faces, name: name.into() }
}

fn f(v: f64) -> String { format!("{:.6}", v) }

/// 生成 STEP Part 21 文本。每条边独立定义，保证面环绕序可被读回解析。
pub fn to_step(solid: &BrepSolid) -> String {
    let mut lines: Vec<String> = Vec::new();
    let mut next = 1usize;
    let emit = |name: &str, body: String, lines: &mut Vec<String>, next: &mut usize| -> usize {
        let id = *next; *next += 1;
        lines.push(format!("#{}={}({});", id, name, body));
        id
    };
    // 所有唯一顶点 → CARTESIAN_POINT
    let mut point_ids: HashMap<String, usize> = HashMap::new();
    let mut all_points: Vec<[f64; 3]> = Vec::new();
    for face in &solid.faces { for p in &face.loop_pts {
        let k = format!("{},{},{}", f(p[0]), f(p[1]), f(p[2]));
        if !point_ids.contains_key(&k) { all_points.push(*p); point_ids.insert(k, 0); }
    }}
    for p in &all_points {
        let id = emit("CARTESIAN_POINT", format!("'',({},{},{})", f(p[0]), f(p[1]), f(p[2])), &mut lines, &mut next);
        point_ids.insert(format!("{},{},{}", f(p[0]), f(p[1]), f(p[2])), id);
    }
    let mut face_ids = Vec::new();
    for face in &solid.faces {
        let v = &face.loop_pts;
        // 面法向（用于 AXIS2_PLACEMENT_3D 的 axis / refdir）
        let a = v[0]; let b = v[1]; let c = v[2];
        let u = [b[0]-a[0], b[1]-a[1], b[2]-a[2]];
        let w = [c[0]-a[0], c[1]-a[1], c[2]-a[2]];
        let n = [u[1]*w[2]-u[2]*w[1], u[2]*w[0]-u[0]*w[2], u[0]*w[1]-u[1]*w[0]];
        let l = (n[0]*n[0]+n[1]*n[1]+n[2]*n[2]).sqrt().max(1e-12);
        let n = [n[0]/l, n[1]/l, n[2]/l];
        let refdir = if n[0].abs() < 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] };
        let mut oe_ids = Vec::new();
        for i in 0..v.len() {
            let (p, q) = (v[i], v[(i + 1) % v.len()]);
            let pk = format!("{},{},{}", f(p[0]), f(p[1]), f(p[2]));
            let qk = format!("{},{},{}", f(q[0]), f(q[1]), f(q[2]));
            let pid = point_ids[&pk]; let qid = point_ids[&qk];
            let dlen = ((q[0]-p[0]).powi(2) + (q[1]-p[1]).powi(2) + (q[2]-p[2]).powi(2)).sqrt().max(1e-12);
            let dir = emit("DIRECTION", format!("'',({},{},{})", f((q[0]-p[0])/dlen), f((q[1]-p[1])/dlen), f((q[2]-p[2])/dlen)), &mut lines, &mut next);
            let vec = emit("VECTOR", format!("'',#{},{}", dir, f(dlen)), &mut lines, &mut next);
            let line = emit("LINE", format!("'',#{},#{}", pid, vec), &mut lines, &mut next);
            let vp1 = emit("VERTEX_POINT", format!("'',#{}", pid), &mut lines, &mut next);
            let vp2 = emit("VERTEX_POINT", format!("'',#{}", qid), &mut lines, &mut next);
            let ec = emit("EDGE_CURVE", format!("'',#{},#{},#{},.T.", vp1, vp2, line), &mut lines, &mut next);
            oe_ids.push(emit("ORIENTED_EDGE", format!("'',*,*,#{},.T.", ec), &mut lines, &mut next));
        }
        let loop_id = emit("EDGE_LOOP", format!("'',({})", oe_ids.iter().map(|i| format!("#{}", i)).collect::<Vec<_>>().join(",")), &mut lines, &mut next);
        let fb = emit("FACE_BOUND", format!("'',#{},.T.", loop_id), &mut lines, &mut next);
        let origin = emit("CARTESIAN_POINT", format!("'',({},{},{})", f(a[0]), f(a[1]), f(a[2])), &mut lines, &mut next);
        let axis = emit("DIRECTION", format!("'',({},{},{})", f(n[0]), f(n[1]), f(n[2])), &mut lines, &mut next);
        let refd = emit("DIRECTION", format!("'',({},{},{})", f(refdir[0]), f(refdir[1]), f(refdir[2])), &mut lines, &mut next);
        let place = emit("AXIS2_PLACEMENT_3D", format!("'',#{},#{},#{}", origin, axis, refd), &mut lines, &mut next);
        let plane = emit("PLANE", format!("'',#{}", place), &mut lines, &mut next);
        face_ids.push(emit("ADVANCED_FACE", format!("'',(#{}),#{},.T.", fb, plane), &mut lines, &mut next));
    }
    let shell = emit("CLOSED_SHELL", format!("'',({})", face_ids.iter().map(|i| format!("#{}", i)).collect::<Vec<_>>().join(",")), &mut lines, &mut next);
    emit("MANIFOLD_SOLID_BREP", format!("'{}',#{}", solid.name.replace('\'', ""), shell), &mut lines, &mut next);

    let mut out = String::from("ISO-10303-21;\nHEADER;\n");
    out.push_str("FILE_DESCRIPTION(('inkforge analytic B-rep solid'),'2;1');\n");
    out.push_str("FILE_NAME('model.step','2026-12-27T00:00:00',('inkforge'),(''),'inkforge STEP writer','','');\n");
    out.push_str("FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));\nENDSEC;\nDATA;\n");
    out.push_str(&lines.join("\n"));
    out.push_str("\nENDSEC;\nEND-ISO-10303-21;\n");
    out
}

#[derive(Clone, Debug, PartialEq)]
pub enum VerifyStatus { Pass, Unknown, Fail(String) }

#[derive(Clone, Debug)]
pub struct VerifyReport {
    pub status: VerifyStatus,
    pub faces: usize,
    pub closed_shells: usize,
    pub solids: usize,
    pub readback_volume: f64,
    pub expected_volume: f64,
    pub relative_error: f64,
}

#[derive(Clone, Debug)]
struct Entity { name: String, refs: Vec<usize>, point: Option<[f64; 3]> }

fn parse_entities(text: &str) -> HashMap<usize, Entity> {
    let mut map = HashMap::new();
    for raw in text.lines() {
        let line = raw.trim();
        if !line.starts_with('#') { continue; }
        let eq = match line.find('=') { Some(i) => i, None => continue };
        let id: usize = match line[1..eq].trim().parse() { Ok(v) => v, Err(_) => continue };
        let rest = &line[eq+1..];
        let name = rest.split('(').next().unwrap_or("").trim().to_string();
        // 引用（跳过开头的实体号）
        let mut refs = Vec::new();
        let b = rest.as_bytes(); let mut i = 0;
        while i < b.len() {
            if b[i] == b'#' {
                let st = i; i += 1;
                while i < b.len() && b[i].is_ascii_digit() { i += 1; }
                if i > st + 1 { if let Ok(v) = rest[st+1..i].parse::<usize>() { refs.push(v); } }
            } else { i += 1; }
        }
        // 三元组坐标：扫描每个 (...) 片段，取第一个恰好 3 个浮点数的（跳过 '' 字段所在的外层括号）
        let mut point = None;
        let rb = rest.as_bytes(); let mut j = 0;
        while j < rb.len() {
            if rb[j] == b'(' {
                if let Some(off) = rest[j+1..].find(')') {
                    let parts: Vec<&str> = rest[j+1..j+1+off].split(',').collect();
                    if parts.len() == 3 {
                        if let (Ok(x), Ok(y), Ok(w)) = (parts[0].trim().parse::<f64>(),
                            parts[1].trim().parse::<f64>(), parts[2].trim().parse::<f64>()) {
                            point = Some([x, y, w]); break;
                        }
                    }
                    let _ = off;
                }
            }
            j += 1;
        }
        map.insert(id, Entity { name, refs, point });
    }
    map
}

/// 导出后读回：顺着 ADVANCED_FACE → FACE_BOUND → EDGE_LOOP → ORIENTED_EDGE →
/// EDGE_CURVE → VERTEX_POINT → CARTESIAN_POINT 重建面环，用散度定理重算体积。
pub fn verify_roundtrip(step_text: &str, expected_volume: f64, expected_faces: usize) -> VerifyReport {
    let e = parse_entities(step_text);
    let get = |id: usize| -> Option<&Entity> { e.get(&id) };
    let faces: Vec<usize> = e.iter().filter(|(_, v)| v.name == "ADVANCED_FACE").map(|(k, _)| *k).collect();
    let shells = e.values().filter(|v| v.name == "CLOSED_SHELL").count();
    let solids = e.values().filter(|v| v.name == "MANIFOLD_SOLID_BREP").count();
    let mut vol = 0.0; let mut valid_faces = 0;
    for fid in &faces {
        let fb = match get(*fid).and_then(|x| x.refs.first()).and_then(|i| get(*i)) { Some(x) => x, None => continue };
        let lp = match fb.refs.first().and_then(|i| get(*i)) { Some(x) => x, None => continue };
        let mut ring: Vec<[f64; 3]> = Vec::new();
        for oe in &lp.refs {
            let ec = match get(*oe).and_then(|x| x.refs.last()).and_then(|i| get(*i)) { Some(x) => x, None => continue };
            let vp = match ec.refs.first().and_then(|i| get(*i)) { Some(x) => x, None => continue };
            if let Some(p) = vp.refs.first().and_then(|i| get(*i)).and_then(|c| c.point) { ring.push(p); }
        }
        if ring.len() < 3 { continue; }
        valid_faces += 1;
        for i in 1..ring.len()-1 {
            let (a, b, c) = (ring[0], ring[i], ring[i+1]);
            vol += (a[0]*(b[1]*c[2]-b[2]*c[1]) - a[1]*(b[0]*c[2]-b[2]*c[0]) + a[2]*(b[0]*c[1]-b[1]*c[0])) / 6.0;
        }
    }
    let readback = vol.abs();
    let err = (readback - expected_volume).abs() / expected_volume.max(1e-9);
    let status = if valid_faces != expected_faces || shells != 1 || solids != 1 {
        VerifyStatus::Fail(format!("拓扑不符：faces {}/{} shells {} solids {}", valid_faces, expected_faces, shells, solids))
    } else if err > 1e-6 {
        VerifyStatus::Fail(format!("体积偏差 {:.6}", err))
    } else { VerifyStatus::Pass };
    VerifyReport { status, faces: valid_faces, closed_shells: shells, solids,
                   readback_volume: readback, expected_volume, relative_error: err }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn step_roundtrip_matches_volume_and_topology() {
        let solid = solid_from_profile(&[(0., 0.), (10., 0.), (10., 10.), (0., 10.)], 5.0, "box");
        assert_eq!(solid.faces.len(), 6);
        assert!((solid.volume() - 500.0).abs() < 1e-6);
        let text = to_step(&solid);
        assert!(text.starts_with("ISO-10303-21;"));
        assert!(text.contains("MANIFOLD_SOLID_BREP"));
        let r = verify_roundtrip(&text, solid.volume(), solid.faces.len());
        assert_eq!(r.status, VerifyStatus::Pass, "{:?}", r);
        assert_eq!(r.faces, 6);
        assert!(r.relative_error < 1e-9);
    }
    #[test]
    fn detects_corrupted_topology() {
        let solid = solid_from_profile(&[(0., 0.), (10., 0.), (10., 10.), (0., 10.)], 5.0, "box");
        let text = to_step(&solid).replace("CLOSED_SHELL", "OPEN_SHELL");
        let r = verify_roundtrip(&text, solid.volume(), 6);
        assert!(matches!(r.status, VerifyStatus::Fail(_)));
    }
}
