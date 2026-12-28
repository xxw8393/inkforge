//! kernels (P5 工程线第一层): 参数表达式、草图约束求解、特征树与依赖重算。
//! 纯 Rust 数值实现：阻尼 Gauss–Newton + 数值 Jacobian + 秩判定（欠/过约束）。

pub mod expr;
pub mod layout;
pub mod solver;
pub mod tree;

use ink_core::{Document, Element};

/// 从场景里提取可用于挤出的闭合 2D 轮廓（Rect / Triangle / Polyline）。
pub fn profiles(doc: &Document) -> Vec<(u64, Vec<(f64, f64)>)> {
    let mut ids: Vec<_> = doc.objects.keys().copied().collect(); ids.sort_unstable();
    let mut out = Vec::new();
    for id in ids {
        let o = &doc.objects[&id];
        let v: Vec<(f64, f64)> = match &o.element {
            Element::Rect { corners } => corners.to_vec(),
            Element::Triangle { vertices } => vertices.to_vec(),
            Element::Polyline { points } => points.clone(),
            Element::Ellipse { center, semi_major, semi_minor, rotation } => {
                let co = rotation.cos(); let si = rotation.sin();
                (0..48).map(|i| {
                    let a = i as f64 / 48.0 * std::f64::consts::TAU;
                    let u = semi_major * a.cos(); let v = semi_minor * a.sin();
                    (center.0 + u * co - v * si, center.1 + u * si + v * co)
                }).collect()
            }
            _ => continue,
        };
        if v.len() >= 3 { out.push((id, v)); }
    }
    out
}

/// 多边形面积（带符号），用于判断轮廓朝向与体积合理性。
pub fn signed_area(v: &[(f64, f64)]) -> f64 {
    let mut a = 0.0;
    for i in 0..v.len() {
        let (x0, y0) = v[i]; let (x1, y1) = v[(i + 1) % v.len()];
        a += x0 * y1 - x1 * y0;
    }
    a / 2.0
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn area_of_unit_square() {
        assert!((signed_area(&[(0., 0.), (1., 0.), (1., 1.), (0., 1.)]) - 1.0).abs() < 1e-9);
    }
}
