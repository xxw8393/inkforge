//! 工程图 SVG：第一角法三视图（长对正、高平齐、宽相等）+ 等轴测视图 + 延伸界线尺寸标注 + 中心线 + GB/T 风格标题栏。
//! 保持纯 Rust 零依赖输出，严格从 Document 可见几何读取，不拿草稿框凑零件。

use ink_core::{Document, Element, LayerRole, RenderPurpose};

fn poly(v: &[(f64, f64)]) -> String {
    v.iter().map(|(x, y)| format!("{:.2},{:.2}", x, y)).collect::<Vec<_>>().join(" ")
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn is_non_part_layer(layer: &str) -> bool {
    let l = layer.to_lowercase();
    layer.contains("图框") || layer.contains("标题栏") || layer.contains("标注")
        || layer.contains("尺寸") || layer.contains("背景") || layer.contains("引导")
        || l.contains("frame") || l.contains("title") || l.contains("dim") || l.contains("guide")
}

/// 取场景里最适合的 2D 轮廓（跳过图框/背景/标注/草稿层；优先零件矩形/折线，其次前景语义闭合轮廓）
pub fn first_profile(doc: &Document) -> Option<Vec<(f64, f64)>> {
    use motifs::{motif, Frame, Part, Shape};
    fn area(v: &[(f64, f64)]) -> f64 {
        let mut a = 0.0;
        for w in v.windows(2) { a += w[0].0 * w[1].1 - w[1].0 * w[0].1; }
        (a + v[v.len() - 1].0 * v[0].1 - v[0].0 * v[v.len() - 1].1).abs() / 2.0
    }
    let mut fallback: Option<Vec<(f64, f64)>> = None;
    let mut best: Option<(f64, Vec<(f64, f64)>)> = None;
    for o in doc.visible_objects(RenderPurpose::Delivery) {
        if matches!(doc.role_of(&o.layer), LayerRole::Background | LayerRole::Seed | LayerRole::Guide) {
            continue;
        }
        if is_non_part_layer(&o.layer) { continue; }
        match &o.element {
            Element::Rect { corners } => return Some(corners.to_vec()),
            Element::Polyline { points } if points.len() >= 3 => {
                if fallback.is_none() { fallback = Some(points.clone()); }
            }
            Element::SemanticInstance { label, bbox, .. } => {
                let frame = Frame { x0: bbox.min_x, y0: bbox.min_y, x1: bbox.max_x, y1: bbox.max_y };
                for Part { shape, .. } in motif(label, &frame) {
                    if let Shape::Polygon(v) = shape {
                        let pts: Vec<(f64, f64)> = v.iter().map(|q| (q[0], q[1])).collect();
                        if pts.len() >= 3 {
                            let a = area(&pts);
                            if best.as_ref().map(|(b, _)| a > *b).unwrap_or(true) { best = Some((a, pts)); }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    fallback.or_else(|| best.map(|(_, v)| v))
}

fn arrow_h(s: &mut String, x: f64, y: f64, dir: f64, color: &str) {
    // dir = +1.0: tip points right; dir = -1.0: tip points left
    let len = 6.5;
    let hw = 1.9;
    s.push_str(&format!(
        "<path d=\"M{:.2} {:.2} L{:.2} {:.2} L{:.2} {:.2} Z\" fill=\"{}\"/>",
        x, y, x - dir * len, y - hw, x - dir * len, y + hw, color
    ));
}

fn arrow_v(s: &mut String, x: f64, y: f64, dir: f64, color: &str) {
    // dir = +1.0: tip points down; dir = -1.0: tip points up
    let len = 6.5;
    let hw = 1.9;
    s.push_str(&format!(
        "<path d=\"M{:.2} {:.2} L{:.2} {:.2} L{:.2} {:.2} Z\" fill=\"{}\"/>",
        x, y, x - hw, y - dir * len, x + hw, y - dir * len, color
    ));
}

/// 水平尺寸标注：带延伸界线（gap + overshoot）、正确朝向实心箭头、白底避让文字
fn dim_h(s: &mut String, x1: f64, x2: f64, y_ref: f64, y_dim: f64, label: &str) {
    let col = "#0f172a";
    let (xa, xb) = if x1 <= x2 { (x1, x2) } else { (x2, x1) };
    let sign = if y_dim >= y_ref { 1.0 } else { -1.0 };
    let gap = 3.0 * sign;
    let over = 4.5 * sign;
    // 延伸界线
    s.push_str(&format!(
        "<line x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" stroke=\"#475569\" stroke-width=\"0.6\"/>",
        xa, y_ref + gap, xa, y_dim + over
    ));
    s.push_str(&format!(
        "<line x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" stroke=\"#475569\" stroke-width=\"0.6\"/>",
        xb, y_ref + gap, xb, y_dim + over
    ));
    // 尺寸线与箭头
    s.push_str(&format!(
        "<line x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" stroke=\"{}\" stroke-width=\"0.75\"/>",
        xa, y_dim, xb, y_dim, col
    ));
    arrow_h(s, xa, y_dim, -1.0, col);
    arrow_h(s, xb, y_dim, 1.0, col);
    let mx = (xa + xb) * 0.5;
    let tw = (label.len() as f64) * 5.2 + 8.0;
    s.push_str(&format!(
        "<rect x=\"{:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"12\" fill=\"#ffffff\" fill-opacity=\"0.92\"/>",
        mx - tw * 0.5, y_dim - 10.5, tw
    ));
    s.push_str(&format!(
        "<text x=\"{:.2}\" y=\"{:.2}\" font-size=\"9.5\" font-weight=\"500\" fill=\"#0f172a\" text-anchor=\"middle\">{}</text>",
        mx, y_dim - 2.0, esc(label)
    ));
}

/// 垂直尺寸标注：带延伸界线、正确朝向箭头、白底避让文字
fn dim_v(s: &mut String, y1: f64, y2: f64, x_ref: f64, x_dim: f64, label: &str) {
    let col = "#0f172a";
    let (ya, yb) = if y1 <= y2 { (y1, y2) } else { (y2, y1) };
    let sign = if x_dim >= x_ref { 1.0 } else { -1.0 };
    let gap = 3.0 * sign;
    let over = 4.5 * sign;
    s.push_str(&format!(
        "<line x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" stroke=\"#475569\" stroke-width=\"0.6\"/>",
        x_ref + gap, ya, x_dim + over, ya
    ));
    s.push_str(&format!(
        "<line x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" stroke=\"#475569\" stroke-width=\"0.6\"/>",
        x_ref + gap, yb, x_dim + over, yb
    ));
    s.push_str(&format!(
        "<line x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" stroke=\"{}\" stroke-width=\"0.75\"/>",
        x_dim, ya, x_dim, yb, col
    ));
    arrow_v(s, x_dim, ya, -1.0, col);
    arrow_v(s, x_dim, yb, 1.0, col);
    let my = (ya + yb) * 0.5;
    let tw = (label.len() as f64) * 5.2 + 8.0;
    let tx = x_dim - 3.5;
    s.push_str(&format!(
        "<g transform=\"rotate(-90 {:.2} {:.2})\"><rect x=\"{:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"12\" fill=\"#ffffff\" fill-opacity=\"0.92\"/><text x=\"{:.2}\" y=\"{:.2}\" font-size=\"9.5\" font-weight=\"500\" fill=\"#0f172a\" text-anchor=\"middle\">{}</text></g>",
        tx, my, tx - tw * 0.5, my - 9.0, tw, tx, my - 0.5, esc(label)
    ));
}

fn centerline(s: &mut String, x1: f64, y1: f64, x2: f64, y2: f64) {
    s.push_str(&format!(
        "<line x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" stroke=\"#64748b\" stroke-width=\"0.6\" stroke-dasharray=\"10 3 2 3\"/>",
        x1, y1, x2, y2
    ));
}

/// 生成专业第一角法工程图（严格统一比例：长对正、高平齐、宽相等）。depth 单位与轮廓一致（mm）。
pub fn drawing_svg(doc: &Document, profile: &[(f64, f64)], depth: f64, title: &str) -> String {
    let total_w = 840.0;
    let total_h = 594.0; // A4 横向等比 (√2 : 1)
    if profile.len() < 3 {
        return format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{}\" height=\"{}\" viewBox=\"0 0 {} {}\" font-family=\"Noto Sans CJK SC, WenQuanYi Micro Hei, sans-serif\">\
            <rect width=\"{}\" height=\"{}\" fill=\"#fff\"/>\
            <rect x=\"12\" y=\"12\" width=\"{}\" height=\"{}\" fill=\"none\" stroke=\"#64748b\" stroke-width=\"0.7\"/>\
            <rect x=\"24\" y=\"20\" width=\"{}\" height=\"{}\" fill=\"none\" stroke=\"#0f172a\" stroke-width=\"1.6\"/>\
            <text x=\"48\" y=\"72\" font-size=\"18\" font-weight=\"600\" fill=\"#0f172a\">2D 交付：无独立挤出实体轮廓</text>\
            <text x=\"48\" y=\"102\" font-size=\"12\" fill=\"#475569\">{}</text></svg>",
            total_w, total_h, total_w, total_h,
            total_w, total_h, total_w - 24.0, total_h - 24.0, total_w - 40.0, total_h - 40.0, esc(title)
        );
    }

    let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for &(x, y) in profile {
        x0 = x0.min(x); y0 = y0.min(y); x1 = x1.max(x); y1 = y1.max(y);
    }
    let w = (x1 - x0).max(1e-3);
    let h = (y1 - y0).max(1e-3);
    let d = depth.max(1e-3);

    let mut s = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{}\" height=\"{}\" viewBox=\"0 0 {} {}\" font-family=\"Noto Sans CJK SC, WenQuanYi Micro Hei, PingFang SC, sans-serif\">",
        total_w, total_h, total_w, total_h
    );
    s.push_str(&format!("<rect width=\"{}\" height=\"{}\" fill=\"#ffffff\"/>", total_w, total_h));

    // 双层图框 + 区域坐标刻度 (GB/T 14689)
    let (fx0, fy0, fx1, fy1) = (26.0, 20.0, total_w - 18.0, total_h - 18.0);
    s.push_str(&format!(
        "<rect x=\"12\" y=\"10\" width=\"{:.2}\" height=\"{:.2}\" fill=\"none\" stroke=\"#94a3b8\" stroke-width=\"0.6\"/>",
        total_w - 22.0, total_h - 20.0
    ));
    s.push_str(&format!(
        "<rect x=\"{}\" y=\"{}\" width=\"{:.2}\" height=\"{:.2}\" fill=\"none\" stroke=\"#0f172a\" stroke-width=\"1.6\"/>",
        fx0, fy0, fx1 - fx0, fy1 - fy0
    ));
    // 水平分格 1..4
    for i in 1..4 {
        let gx = fx0 + (fx1 - fx0) * i as f64 / 4.0;
        s.push_str(&format!("<line x1=\"{:.2}\" y1=\"10\" x2=\"{:.2}\" y2=\"{}\" stroke=\"#94a3b8\" stroke-width=\"0.5\"/>", gx, gx, fy0));
        s.push_str(&format!("<line x1=\"{:.2}\" y1=\"{}\" x2=\"{:.2}\" y2=\"{:.2}\" stroke=\"#94a3b8\" stroke-width=\"0.5\"/>", gx, fy1, gx, total_h - 10.0));
    }
    for i in 0..4 {
        let gx = fx0 + (fx1 - fx0) * (i as f64 + 0.5) / 4.0;
        s.push_str(&format!("<text x=\"{:.2}\" y=\"17\" font-size=\"7.5\" fill=\"#64748b\" text-anchor=\"middle\">{}</text>", gx, i + 1));
        s.push_str(&format!("<text x=\"{:.2}\" y=\"{:.2}\" font-size=\"7.5\" fill=\"#64748b\" text-anchor=\"middle\">{}</text>", gx, total_h - 11.5, i + 1));
    }
    // 垂直分格 A..C
    let rows = ["A", "B", "C"];
    for i in 1..3 {
        let gy = fy0 + (fy1 - fy0) * i as f64 / 3.0;
        s.push_str(&format!("<line x1=\"12\" y1=\"{:.2}\" x2=\"{}\" y2=\"{:.2}\" stroke=\"#94a3b8\" stroke-width=\"0.5\"/>", gy, fx0, gy));
        s.push_str(&format!("<line x1=\"{}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" stroke=\"#94a3b8\" stroke-width=\"0.5\"/>", fx1, gy, total_w - 10.0, gy));
    }
    for i in 0..3 {
        let gy = fy0 + (fy1 - fy0) * (i as f64 + 0.5) / 3.0 + 2.5;
        s.push_str(&format!("<text x=\"19\" y=\"{:.2}\" font-size=\"7.5\" fill=\"#64748b\" text-anchor=\"middle\">{}</text>", gy, rows[i]));
        s.push_str(&format!("<text x=\"{:.2}\" y=\"{:.2}\" font-size=\"7.5\" fill=\"#64748b\" text-anchor=\"middle\">{}</text>", total_w - 14.0, gy, rows[i]));
    }

    // 第一角法三视图统一比例计算：长(w)对正，高(d)平齐，宽(h)相等
    let area_x0 = fx0 + 48.0;
    let area_y0 = fy0 + 38.0;
    let area_w = 500.0;
    let area_h = 415.0;
    let view_gap = 68.0;
    let sc_x = (area_w - view_gap) / (w + h);
    let sc_y = (area_h - view_gap) / (d + h);
    let sc = sc_x.min(sc_y).clamp(0.05, 20.0);
    // 选取最接近工程标准比例的标注文字
    let ratio_text = if sc >= 1.0 {
        format!("{:.2}:1", sc)
    } else {
        format!("1:{:.2}", 1.0 / sc)
    };

    let fw = w * sc;
    let fh = d * sc;
    let th = h * sc;
    let sw = h * sc;

    // 视图锚点：Front 左上，Top 正下（长对正），Side 正右（高平齐）
    let front_x = area_x0 + 18.0;
    let front_y = area_y0 + 30.0;
    let top_x = front_x;
    let top_y = front_y + fh + view_gap;
    let side_x = front_x + fw + view_gap;
    let side_y = front_y;

    // 投影辅助细点划线（长对正 / 高平齐）
    let guide_st = "stroke=\"#cbd5e1\" stroke-width=\"0.6\" stroke-dasharray=\"3 3\"";
    s.push_str(&format!("<line x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" {}/>", front_x, front_y + fh, top_x, top_y, guide_st));
    s.push_str(&format!("<line x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" {}/>", front_x + fw, front_y + fh, top_x + fw, top_y, guide_st));
    s.push_str(&format!("<line x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" {}/>", front_x + fw, front_y, side_x, side_y, guide_st));
    s.push_str(&format!("<line x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" {}/>", front_x + fw, front_y + fh, side_x, side_y + fh, guide_st));

    let edge = "fill=\"#f1f5f9\" stroke=\"#0f172a\" stroke-width=\"1.7\" stroke-linejoin=\"round\"";
    let edge_none = "fill=\"none\" stroke=\"#0f172a\" stroke-width=\"1.5\" stroke-linejoin=\"round\"";

    // 1. 前视图 FRONT (X × Z)
    s.push_str(&format!("<text x=\"{:.2}\" y=\"{:.2}\" font-size=\"10.5\" font-weight=\"600\" fill=\"#334155\">主视图 FRONT</text>", front_x, front_y - 12.0));
    s.push_str(&format!("<rect x=\"{:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"{:.2}\" {}/>", front_x, front_y, fw, fh, edge));
    for &(px, _) in profile {
        let vx = front_x + (px - x0) * sc;
        if vx > front_x + 0.5 && vx < front_x + fw - 0.5 {
            s.push_str(&format!("<line x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" stroke=\"#334155\" stroke-width=\"1.0\"/>", vx, front_y, vx, front_y + fh));
        }
    }
    centerline(&mut s, front_x + fw * 0.5, front_y - 8.0, front_x + fw * 0.5, front_y + fh + 8.0);
    dim_h(&mut s, front_x, front_x + fw, front_y + fh, front_y + fh + 24.0, &format!("{:.1} mm", w));
    dim_v(&mut s, front_y, front_y + fh, front_x, front_x - 24.0, &format!("{:.1} mm", d));

    // 2. 俯视图 TOP (X × Y) — 与主视图严格长对正
    s.push_str(&format!("<text x=\"{:.2}\" y=\"{:.2}\" font-size=\"10.5\" font-weight=\"600\" fill=\"#334155\">俯视图 TOP</text>", top_x, top_y - 12.0));
    let top_pts: Vec<(f64, f64)> = profile.iter().map(|&(px, py)| (top_x + (px - x0) * sc, top_y + (py - y0) * sc)).collect();
    s.push_str(&format!("<polygon points=\"{}\" {}/>", poly(&top_pts), edge));
    centerline(&mut s, top_x - 8.0, top_y + th * 0.5, top_x + fw + 8.0, top_y + th * 0.5);
    centerline(&mut s, top_x + fw * 0.5, top_y - 8.0, top_x + fw * 0.5, top_y + th + 8.0);
    dim_v(&mut s, top_y, top_y + th, top_x, top_x - 24.0, &format!("{:.1} mm", h));

    // 3. 左视图 SIDE (Y × Z) — 与主视图严格高平齐
    s.push_str(&format!("<text x=\"{:.2}\" y=\"{:.2}\" font-size=\"10.5\" font-weight=\"600\" fill=\"#334155\">侧视图 SIDE</text>", side_x, side_y - 12.0));
    s.push_str(&format!("<rect x=\"{:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"{:.2}\" {}/>", side_x, side_y, sw, fh, edge));
    for &(_, py) in profile {
        let vx = side_x + (py - y0) * sc;
        if vx > side_x + 0.5 && vx < side_x + sw - 0.5 {
            s.push_str(&format!("<line x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" stroke=\"#334155\" stroke-width=\"1.0\"/>", vx, side_y, vx, side_y + fh));
        }
    }
    centerline(&mut s, side_x + sw * 0.5, side_y - 8.0, side_x + sw * 0.5, side_y + fh + 8.0);

    // 45° 宽相等斜线辅助（连接俯视图底边/顶边到侧视图）
    let miter_x = side_x;
    let miter_y = top_y;
    let miter_len = sw.max(th) + 12.0;
    s.push_str(&format!(
        "<line x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" stroke=\"#94a3b8\" stroke-width=\"0.6\" stroke-dasharray=\"4 3\"/>",
        miter_x - 6.0, miter_y - 6.0, miter_x + miter_len, miter_y + miter_len
    ));

    // 4. 等轴测视图 ISO（独立面板，带顶面填充与背面虚线消隐）
    let iso_x = fx1 - 245.0;
    let iso_y = fy0 + 250.0;
    let iso_w = 228.0;
    let iso_h = 195.0;
    s.push_str(&format!(
        "<rect x=\"{:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"{:.2}\" fill=\"#f8fafc\" stroke=\"#cbd5e1\" stroke-width=\"0.9\"/>",
        iso_x, iso_y, iso_w, iso_h
    ));
    s.push_str(&format!(
        "<text x=\"{:.2}\" y=\"{:.2}\" font-size=\"10.5\" font-weight=\"600\" fill=\"#334155\">等轴测 ISO</text>",
        iso_x + 10.0, iso_y + 18.0
    ));
    let proj_iso = |x: f64, y: f64, z: f64| {
        let u = x - x0;
        let v = y - y0;
        (u * 0.866 - v * 0.866, u * 0.5 + v * 0.5 - z * 0.92)
    };
    let bot_raw: Vec<(f64, f64)> = profile.iter().map(|&(x, y)| proj_iso(x, y, 0.0)).collect();
    let top_raw: Vec<(f64, f64)> = profile.iter().map(|&(x, y)| proj_iso(x, y, d)).collect();
    let (mut u0, mut v0, mut u1, mut v1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for &(u, v) in bot_raw.iter().chain(top_raw.iter()) {
        u0 = u0.min(u); v0 = v0.min(v); u1 = u1.max(u); v1 = v1.max(v);
    }
    let isc = ((iso_w - 36.0) / (u1 - u0).max(1e-6)).min((iso_h - 48.0) / (v1 - v0).max(1e-6));
    let ox_iso = iso_x + (iso_w - (u1 - u0) * isc) * 0.5;
    let oy_iso = iso_y + 28.0 + (iso_h - 40.0 - (v1 - v0) * isc) * 0.5;
    let map_iso = |u: f64, v: f64| (ox_iso + (u - u0) * isc, oy_iso + (v - v0) * isc);
    let pbot: Vec<(f64, f64)> = bot_raw.iter().map(|&(u, v)| map_iso(u, v)).collect();
    let ptop: Vec<(f64, f64)> = top_raw.iter().map(|&(u, v)| map_iso(u, v)).collect();

    // 底层后轮廓用虚线（近似消隐）
    s.push_str(&format!("<polygon points=\"{}\" fill=\"none\" stroke=\"#64748b\" stroke-width=\"0.9\" stroke-dasharray=\"3.5 2.5\"/>", poly(&pbot)));
    // 侧面与立棱
    let n = pbot.len();
    for i in 0..n {
        let j = (i + 1) % n;
        let front_edge = pbot[i].1.max(pbot[j].1) >= ptop[i].1.min(ptop[j].1);
        if front_edge {
            s.push_str(&format!(
                "<polygon points=\"{:.2},{:.2} {:.2},{:.2} {:.2},{:.2} {:.2},{:.2}\" fill=\"#e2e8f0\" fill-opacity=\"0.65\" stroke=\"#1e293b\" stroke-width=\"1.2\" stroke-linejoin=\"round\"/>",
                pbot[i].0, pbot[i].1, pbot[j].0, pbot[j].1, ptop[j].0, ptop[j].1, ptop[i].0, ptop[i].1
            ));
        }
    }
    // 顶面实色浅填 + 粗实线
    s.push_str(&format!("<polygon points=\"{}\" fill=\"#f8fafc\" fill-opacity=\"0.95\" stroke=\"#0f172a\" stroke-width=\"1.5\" stroke-linejoin=\"round\"/>", poly(&ptop)));
    let _ = edge_none;

    // GB/T 风格标题栏（右下角）
    let tb_w = 360.0;
    let tb_h = 84.0;
    let tb_x = fx1 - tb_w;
    let tb_y = fy1 - tb_h;
    s.push_str(&format!("<rect x=\"{:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"{:.2}\" fill=\"#ffffff\" stroke=\"#0f172a\" stroke-width=\"1.5\"/>", tb_x, tb_y, tb_w, tb_h));
    let mid_y = tb_y + 44.0;
    s.push_str(&format!("<line x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" stroke=\"#0f172a\" stroke-width=\"0.9\"/>", tb_x, mid_y, tb_x + tb_w, mid_y));
    let c1 = tb_x + 180.0;
    let c2 = tb_x + 270.0;
    s.push_str(&format!("<line x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" stroke=\"#0f172a\" stroke-width=\"0.9\"/>", c1, tb_y, c1, tb_y + tb_h));
    s.push_str(&format!("<line x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" stroke=\"#0f172a\" stroke-width=\"0.9\"/>", c2, mid_y, c2, tb_y + tb_h));
    let c0 = tb_x + 90.0;
    s.push_str(&format!("<line x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" stroke=\"#0f172a\" stroke-width=\"0.9\"/>", c0, mid_y, c0, tb_y + tb_h));

    // 上排：图名 + 第一角法投影符号
    s.push_str(&format!("<text x=\"{:.2}\" y=\"{:.2}\" font-size=\"8.5\" fill=\"#64748b\">图名 TITLE</text>", tb_x + 10.0, tb_y + 14.0));
    s.push_str(&format!("<text x=\"{:.2}\" y=\"{:.2}\" font-size=\"14\" font-weight=\"600\" fill=\"#0f172a\">{}</text>", tb_x + 10.0, tb_y + 34.0, esc(title)));
    s.push_str(&format!("<text x=\"{:.2}\" y=\"{:.2}\" font-size=\"8.5\" fill=\"#64748b\">投影 PROJECTION</text>", c1 + 10.0, tb_y + 14.0));
    // 第一角法标准圆锥台+双圆符号
    let sy = tb_y + 30.0;
    s.push_str(&format!("<polygon points=\"{:.2},{:.2} {:.2},{:.2} {:.2},{:.2} {:.2},{:.2}\" fill=\"none\" stroke=\"#0f172a\" stroke-width=\"1.0\"/>", c1 + 14.0, sy - 6.0, c1 + 36.0, sy - 10.0, c1 + 36.0, sy + 10.0, c1 + 14.0, sy + 6.0));
    s.push_str(&format!("<circle cx=\"{:.2}\" cy=\"{:.2}\" r=\"9\" fill=\"none\" stroke=\"#0f172a\" stroke-width=\"1.0\"/>", c1 + 54.0, sy));
    s.push_str(&format!("<circle cx=\"{:.2}\" cy=\"{:.2}\" r=\"5\" fill=\"none\" stroke=\"#0f172a\" stroke-width=\"1.0\"/>", c1 + 54.0, sy));
    s.push_str(&format!("<text x=\"{:.2}\" y=\"{:.2}\" font-size=\"10.5\" fill=\"#0f172a\">第一角法</text>", c1 + 72.0, sy + 4.0));

    // 下排：单位 / 比例 / 修订 / 制图
    let cells = [
        (tb_x, "单位 UNIT", "mm"),
        (c0, "比例 SCALE", ratio_text.as_str()),
        (c1, "修订 REV", &format!("修订 rev{}", doc.revision)),
        (c2, "制图 ENGINE", "InkForge"),
    ];
    for (cx, lbl, val) in cells {
        s.push_str(&format!("<text x=\"{:.2}\" y=\"{:.2}\" font-size=\"8.5\" fill=\"#64748b\">{}</text>", cx + 8.0, mid_y + 13.0, lbl));
        s.push_str(&format!("<text x=\"{:.2}\" y=\"{:.2}\" font-size=\"11\" font-weight=\"500\" fill=\"#0f172a\">{}</text>", cx + 8.0, mid_y + 30.0, esc(val)));
    }

    s.push_str("</svg>");
    s
}


#[cfg(test)]
mod tests {
    use super::*;
    use ink_core::{Origin, SceneObject};
    #[test]
    fn drawing_has_views_dims_and_titleblock() {
        let mut d = Document::new(); d.revision = 3;
        d.objects.insert(1, SceneObject {
            id: 1, element: Element::Rect { corners: [(0., 0.), (100., 0.), (100., 60.), (0., 60.)] },
            source_strokes: vec![1], origin: Origin::Geometric, confidence: 1.0,
            locked: false, layer: "default".into(), explanation: "正交吸附".into(),
            paint: None, z_order: 0, supersedes: vec![], slot_overrides: std::collections::HashMap::new(),
        });
        let p = first_profile(&d).unwrap();
        let s = drawing_svg(&d, &p, 12.0, "支架基座");
        assert!(s.contains("主视图")); assert!(s.contains("等轴测"));
        assert!(s.contains("100.0 mm")); assert!(s.contains("修订 rev3"));
    }
}
