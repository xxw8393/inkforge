//! evidence (P4): 执行后回看。软件光栅化 + 可量化 measure + diff 热力图 + 修订版绑定。
//! 纯标准库，无需 GPU / 模型。所有视觉证据都关联到生成它的 revision。

use ink_core::{Document, Element, Origin};

pub const WHITE: [u8; 3] = [255, 255, 255];

#[derive(Clone, Debug)]
pub struct Raster { pub w: usize, pub h: usize, pub px: Vec<[u8; 3]> }

impl Raster {
    pub fn new(w: usize, h: usize) -> Self { Raster { w, h, px: vec![WHITE; w * h] } }
    pub fn at(&self, x: usize, y: usize) -> [u8; 3] { self.px[y * self.w + x] }
    pub fn set(&mut self, x: usize, y: usize, c: [u8; 3]) {
        if x < self.w && y < self.h { self.px[y * self.w + x] = c; }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Viewport { pub min_x: f64, pub min_y: f64, pub max_x: f64, pub max_y: f64 }

impl Viewport {
    pub fn of(doc: &Document, pad: f64) -> Self {
        if let Some(vp) = doc.viewport {
            return Viewport { min_x: vp.min_x, min_y: vp.min_y, max_x: vp.max_x, max_y: vp.max_y };
        }
        let mut v = Viewport { min_x: f64::MAX, min_y: f64::MAX, max_x: f64::MIN, max_y: f64::MIN };
        for o in doc.visible_objects(ink_core::RenderPurpose::Delivery) {
            for (x, y) in element_points(&o.element) {
                v.min_x = v.min_x.min(x); v.min_y = v.min_y.min(y);
                v.max_x = v.max_x.max(x); v.max_y = v.max_y.max(y);
            }
        }
        if v.min_x > v.max_x { return Viewport { min_x: 0.0, min_y: 0.0, max_x: 100.0, max_y: 100.0 }; }
        Viewport { min_x: v.min_x - pad, min_y: v.min_y - pad, max_x: v.max_x + pad, max_y: v.max_y + pad }
    }
    fn map(&self, x: f64, y: f64, w: usize, h: usize) -> (isize, isize) {
        (((x - self.min_x) / (self.max_x - self.min_x) * w as f64) as isize,
         ((y - self.min_y) / (self.max_y - self.min_y) * h as f64) as isize)
    }
}

fn element_points(e: &Element) -> Vec<(f64, f64)> {
    match e {
        Element::Line { from, to } => vec![*from, *to],
        Element::Rect { corners } => corners.to_vec(),
        Element::Triangle { vertices } => vertices.to_vec(),
        Element::Polyline { points } => points.clone(),
        Element::CubicPath { d, .. } => ink_core::cubic_path_points(d),
        Element::Ellipse { center, semi_major, semi_minor, .. } => vec![
            (center.0 - semi_major, center.1 - semi_minor), (center.0 + semi_major, center.1 + semi_minor)],
        Element::Text { content, x, y, size, .. } => {
            let w = ink_core::text_width(content, *size);
            vec![(*x, *y - size), (*x + w, *y + size * 0.2)]
        },
        Element::SemanticInstance { bbox, .. } => vec![(bbox.min_x, bbox.min_y), (bbox.max_x, bbox.max_y)],
    }
}

/// 来源颜色：几何确定=深蓝，模型推测=橙，用户指定=绿。视觉回看里来源也可见。
pub fn origin_color(o: Origin) -> [u8; 3] {
    match o {
        Origin::Geometric => [31, 41, 55],
        Origin::ModelGuess => [217, 119, 6],
        Origin::UserSpecified => [5, 150, 105],
    }
}

fn line(r: &mut Raster, a: (isize, isize), b: (isize, isize), c: [u8; 3]) {
    let (mut x0, mut y0) = a; let (x1, y1) = b;
    let dx = (x1 - x0).abs(); let dy = (y1 - y0).abs();
    let sx = if x0 < x1 { 1 } else { -1 }; let sy = if y0 < y1 { 1 } else { -1 };
    let mut err = dx - dy;
    loop {
        if x0 >= 0 && y0 >= 0 { r.set(x0 as usize, y0 as usize, c); }
        if x0 == x1 && y0 == y1 { break; }
        let e2 = 2 * err;
        if e2 > -dy { err -= dy; x0 += sx; }
        if e2 < dx { err += dx; y0 += sy; }
    }
}

/// 把场景渲染成参考/预览图。图层顺序稳定，来源决定颜色。
pub fn rasterize(doc: &Document, vp: Viewport, w: usize, h: usize) -> Raster {
    let mut r = Raster::new(w, h);
    let tethers = motifs::tether::tethers(doc);
    for o in doc.visible_objects(ink_core::RenderPurpose::Delivery) {
        let c = origin_color(o.origin);
        let mut segs: Vec<((f64, f64), (f64, f64))> = Vec::new();
        match &o.element {
            Element::Line { from, to } => segs.push((*from, *to)),
            Element::Rect { .. } | Element::Triangle { .. } => {
                let v: &[(f64, f64)] = match &o.element {
                    Element::Rect { corners } => corners.as_slice(),
                    Element::Triangle { vertices } => vertices.as_slice(),
                    _ => unreachable!(),
                };
                for i in 0..v.len() { segs.push((v[i], v[(i + 1) % v.len()])); }
            }
            Element::Polyline { points } => {
                for w2 in points.windows(2) { segs.push((w2[0], w2[1])); }
            }
            Element::CubicPath { d, closed } => {
                let cmds = ink_core::parse_cubic_path(d);
                let mut fsegs = ink_core::flatten_path_cmds(&cmds, 16);
                if *closed && !d.contains('Z') && !d.contains('z') {
                    if let (Some(first), Some(last)) = (fsegs.first(), fsegs.last()) {
                        fsegs.push((last.1, first.0));
                    }
                }
                segs.extend(fsegs);
            }
            Element::Ellipse { center, semi_major, semi_minor, rotation } => {
                let co = rotation.cos(); let si = rotation.sin();
                let pt = |a: f64| {
                    let u = semi_major * a.cos(); let v = semi_minor * a.sin();
                    (center.0 + u * co - v * si, center.1 + u * si + v * co)
                };
                for i in 0..128 {
                    segs.push((pt(i as f64 / 128.0 * std::f64::consts::TAU),
                               pt((i + 1) as f64 / 128.0 * std::f64::consts::TAU)));
                }
            }
            Element::Text { content, x, y, size, .. } => {
                let w = ink_core::text_width(content, *size);
                let (x1, y1) = (*x, *y - size); let (x2, y2) = (*x + w, *y);
                segs.extend_from_slice(&[((x1, y1), (x2, y1)), ((x2, y1), (x2, y2)),
                                         ((x2, y2), (x1, y2)), ((x1, y2), (x1, y1))]);
            }
            Element::SemanticInstance { label, bbox, .. } => {
                let frame = motifs::Frame { x0: bbox.min_x, y0: bbox.min_y,
                                            x1: bbox.max_x, y1: bbox.max_y };
                segs.extend(motifs::to_segments(&motifs::motif(label, &frame)));
                for t in tethers.iter().filter(|t| t.holder == o.id) { segs.extend(t.rein_segments()); }
            }
        }
        for (a, b) in segs {
            line(&mut r, vp.map(a.0, a.1, w, h), vp.map(b.0, b.1, w, h), c);
        }
    }
    r
}

fn luma(c: [u8; 3]) -> f64 { 0.299 * c[0] as f64 + 0.587 * c[1] as f64 + 0.114 * c[2] as f64 }

#[derive(Clone, Debug)]
pub struct CellReport { pub col: usize, pub row: usize, pub error: f64, pub hint: &'static str }

#[derive(Clone, Debug)]
pub struct MeasureReport {
    pub revision: u64,
    pub error: f64,                 // 0 = 与参考完全一致
    pub worst_cells: Vec<CellReport>,
    pub all_cells: Vec<CellReport>,
    pub palette: Vec<([u8; 3], f64)>, // 主色 -> 面积占比
    pub sample_points: Vec<(usize, usize, [u8; 3])>, // ≤40 逐点颜色
    pub scan: Vec<(usize, usize, [u8; 3])>,          // 沿中线的颜色分段
}

/// 量化误差、最差网格单元、主色调、逐点采样、沿线扫描。
pub fn measure(doc: &Document, vp: Viewport, cur: &Raster, reference: Option<&Raster>,
               cols: usize, rows: usize) -> MeasureReport {
    let (w, h) = (cur.w, cur.h);
    let refpx: Vec<[u8; 3]> = match reference {
        Some(r) if r.w == w && r.h == h => r.px.clone(),
        _ => cur.px.clone(), // 无参考时误差为 0，其余度量照常工作
    };
    let mut total = 0.0;
    for i in 0..w * h { total += (luma(cur.px[i]) - luma(refpx[i])).abs() / 255.0; }
    let error = total / (w * h) as f64;
    let mut all_cells = Vec::new();
    for row in 0..rows {
        for col in 0..cols {
            let (x0, x1) = (col * w / cols, ((col + 1) * w / cols).max(col * w / cols + 1));
            let (y0, y1) = (row * h / rows, ((row + 1) * h / rows).max(row * h / rows + 1));
            let mut e = 0.0; let mut n = 0;
            let mut lc = 0.0; let mut lr = 0.0;
            for y in y0..y1.min(h) { for x in x0..x1.min(w) {
                let i = y * w + x;
                e += (luma(cur.px[i]) - luma(refpx[i])).abs() / 255.0;
                lc += luma(cur.px[i]); lr += luma(refpx[i]); n += 1;
            }}
            if n == 0 { continue; }
            all_cells.push(CellReport { col, row, error: e / n as f64,
                hint: if lc > lr + 5.0 { "偏亮" } else if lr > lc + 5.0 { "偏暗" } else { "接近" } });
        }
    }
    let mut worst = all_cells.clone();
    worst.sort_by(|a, b| b.error.total_cmp(&a.error).then(a.row.cmp(&b.row)).then(a.col.cmp(&b.col)));
    worst.truncate(10);
    // 主色调：量化到 5 bit/通道，统计占比；占比相同按 RGB 升序，保证离线回放逐字节一致
    let mut bins: std::collections::BTreeMap<[u8; 3], usize> = std::collections::BTreeMap::new();
    for &c in &cur.px {
        let q = [c[0] / 8 * 8, c[1] / 8 * 8, c[2] / 8 * 8];
        *bins.entry(q).or_insert(0) += 1;
    }
    let mut palette: Vec<([u8; 3], f64)> = bins.into_iter()
        .map(|(c, n)| (c, n as f64 / (w * h) as f64)).collect();
    palette.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    palette.truncate(12);
    let mut sample_points = Vec::new();
    for i in 0..40u64 {
        let x = ((i * 37 + 13) % w as u64) as usize;
        let y = ((i * 53 + 7) % h as u64) as usize;
        sample_points.push((x, y, cur.at(x, y)));
    }
    // 沿水平中线做颜色分段扫描
    let mut scan = Vec::new();
    let y = h / 2; let mut start = 0;
    for x in 1..=w {
        if x == w || cur.at(x.min(w - 1), y) != cur.at(start, y) {
            if x - start >= 2 { scan.push((start, x, cur.at(start, y))); }
            start = x;
        }
    }
    let _ = vp;
    MeasureReport { revision: doc.revision, error, worst_cells: worst, all_cells, palette, sample_points, scan }
}

/// diff 热力图：亮度/色度/边缘三通道，权重 0.3 / 0.45 / 0.25，按 97 百分位归一化。
pub fn diff_heatmap(cur: &Raster, reference: &Raster) -> Raster {
    let (w, h) = (cur.w, cur.h);
    if reference.w != w || reference.h != h { return Raster::new(w, h); }
    let sobel = |r: &Raster, x: usize, y: usize| -> f64 {
        let g = |xx: usize, yy: usize| luma(r.at(xx.min(w - 1), yy.min(h - 1)));
        let (xm, ym, xp, yp) = (x.saturating_sub(1), y.saturating_sub(1), x + 1, y + 1);
        let gx = g(xp, ym) + 2.0 * g(xp, y) + g(xp, yp)
               - g(xm, ym) - 2.0 * g(xm, y) - g(xm, yp);
        let gy = g(xm, yp) + 2.0 * g(x, yp) + g(xp, yp)
               - g(xm, ym) - 2.0 * g(x, ym) - g(xp, ym);
        (gx * gx + gy * gy).sqrt() / 1020.0
    };
    let mut raw = vec![0.0f64; w * h];
    for y in 0..h { for x in 0..w {
        let a = cur.at(x, y); let b = reference.at(x, y);
        let d_luma = (luma(a) - luma(b)).abs() / 255.0;
        let d_chroma = (((a[0] as f64 - b[0] as f64) - (a[1] as f64 - b[1] as f64)).abs()
                      + ((a[2] as f64 - b[2] as f64) - (a[1] as f64 - b[1] as f64)).abs()) / 510.0;
        let d_edge = (sobel(cur, x, y) - sobel(reference, x, y)).abs();
        raw[y * w + x] = 0.3 * d_luma + 0.45 * d_chroma + 0.25 * d_edge;
    }}
    let mut sorted = raw.clone(); sorted.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let p97 = sorted[(sorted.len() * 97 / 100).min(sorted.len() - 1)].max(1e-6);
    let band: [[u8; 3]; 5] = [[20, 24, 82], [37, 99, 235], [6, 182, 212], [250, 204, 21], [220, 38, 38]];
    let mut out = Raster::new(w, h);
    for y in 0..h { for x in 0..w {
        let t = (raw[y * w + x] / p97).min(1.0);
        let idx = ((t * 4.0).floor() as usize).min(4);
        out.set(x, y, band[idx]);
    }}
    out
}

pub fn write_ppm(r: &Raster, path: &str) -> std::io::Result<()> {
    use std::io::Write;
    let mut f = std::fs::File::create(path)?;
    write!(f, "P6\n{} {}\n255\n", r.w, r.h)?;
    for c in &r.px { f.write_all(&[c[0], c[1], c[2]])?; }
    Ok(())
}

/// 带网格与坐标标注的预览 SVG（供人审图 / 缩略图检查）
pub fn preview_svg(doc: &Document, vp: Viewport, cols: usize, rows: usize) -> String {
    let w = 640.0; let h = 640.0 * (vp.max_y - vp.min_y) / (vp.max_x - vp.min_x).max(1e-6);
    let mut s = format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{}\" height=\"{}\" viewBox=\"{} {} {} {}\">",
                        w, h, vp.min_x, vp.min_y, vp.max_x - vp.min_x, vp.max_y - vp.min_y);
    s.push_str("<rect x=\"0\" y=\"0\" width=\"100%\" height=\"100%\" fill=\"white\"/>");
    for c in 1..cols { let x = vp.min_x + (vp.max_x - vp.min_x) * c as f64 / cols as f64;
        s.push_str(&format!("<line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" stroke=\"#e5e7eb\" stroke-width=\"0.5\"/>", x, vp.min_y, x, vp.max_y)); }
    for r in 1..rows { let y = vp.min_y + (vp.max_y - vp.min_y) * r as f64 / rows as f64;
        s.push_str(&format!("<line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" stroke=\"#e5e7eb\" stroke-width=\"0.5\"/>", vp.min_x, y, vp.max_x, y)); }
    let mut ids: Vec<_> = doc.objects.keys().copied().collect(); ids.sort_unstable();
    for id in ids {
        let o = &doc.objects[&id];
        if doc.hidden_layers.contains(&o.layer) { continue; }
        let col = match o.origin { Origin::Geometric => "#1f2937", Origin::ModelGuess => "#d97706", Origin::UserSpecified => "#059669" };
        // 语义实例用 motif 的真实线段，不能用 bbox 两点画对角线
        let segs: Vec<((f64,f64),(f64,f64))> = if let Element::SemanticInstance { label, bbox, .. } = &o.element {
            let frame = motifs::Frame { x0: bbox.min_x, y0: bbox.min_y, x1: bbox.max_x, y1: bbox.max_y };
            let mut segs = motifs::to_segments(&motifs::motif(label, &frame));
            for t in motifs::tether::tethers(doc).iter().filter(|t| t.holder == o.id) { segs.extend(t.rein_segments()); }
            segs
        } else {
            let pts = element_points(&o.element);
            pts.windows(2).map(|w| (w[0], w[1])).collect()
        };
        for (a, b) in segs {
            s.push_str(&format!("<line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" stroke=\"{}\" stroke-width=\"1.5\"/>",
                                a.0, a.1, b.0, b.1, col));
        }
    }
    s.push_str("</svg>");
    s
}

#[derive(Clone, Debug)]
pub struct Evidence {
    pub revision: u64,
    pub intent: String,
    pub error: f64,
    pub worst: Vec<(usize, usize)>,
    pub palette_bins: usize,
    pub grid: (usize, usize),
}

/// 证据存储：每条绑定生成它的 revision，杜绝"看了旧截图改了新代码"。
#[derive(Clone, Debug, Default)]
pub struct EvidenceStore { pub records: Vec<Evidence> }

impl EvidenceStore {
    pub fn record(&mut self, doc: &Document, intent: &str, m: &MeasureReport, grid: (usize, usize)) -> Evidence {
        let e = Evidence {
            revision: doc.revision, intent: intent.into(), error: m.error,
            worst: m.worst_cells.iter().map(|c| (c.col, c.row)).collect(),
            palette_bins: m.palette.len(), grid,
        };
        self.records.push(e.clone()); e
    }
    pub fn for_revision(&self, rev: u64) -> Option<&Evidence> {
        self.records.iter().rev().find(|e| e.revision == rev)
    }
    pub fn latest(&self) -> Option<&Evidence> { self.records.last() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ink_core::{Document, SceneObject};
    fn doc_with_line() -> Document {
        let mut d = Document::new();
        d.objects.insert(1, SceneObject {
            id: 1, element: Element::Line { from: (0.0, 0.0), to: (100.0, 0.0) },
            source_strokes: vec![1], origin: Origin::Geometric, confidence: 1.0,
            locked: false, layer: "default".into(), explanation: "正交吸附".into(),
            paint: None, z_order: 0, supersedes: vec![], slot_overrides: std::collections::HashMap::new(),
        });
        d
    }
    #[test]
    fn rasterize_and_measure() {
        let d = doc_with_line();
        let vp = Viewport::of(&d, 10.0);
        let r = rasterize(&d, vp, 96, 96);
        assert!(r.px.iter().any(|c| *c == origin_color(Origin::Geometric)));
        let m = measure(&d, vp, &r, None, 6, 8);
        assert_eq!(m.error, 0.0);
        assert!(!m.all_cells.is_empty());
        assert!(!m.palette.is_empty());
        assert_eq!(m.sample_points.len(), 40);
    }
    #[test]
    fn diff_detects_shift() {
        let d = doc_with_line();
        let vp = Viewport::of(&d, 10.0);
        let a = rasterize(&d, vp, 64, 64);
        let mut d2 = d.clone();
        if let Some(o) = d2.objects.get_mut(&1) { o.element = Element::Line { from: (30.0, 0.0), to: (100.0, 0.0) }; }
        let b = rasterize(&d2, vp, 64, 64);
        let m = measure(&d2, vp, &b, Some(&a), 6, 8);
        assert!(m.error > 0.0);
        let heat = diff_heatmap(&b, &a);
        assert_eq!(heat.px.len(), 64 * 64);
    }
    #[test]
    fn evidence_binds_revision() {
        let mut d = doc_with_line(); d.revision = 7;
        let vp = Viewport::of(&d, 10.0);
        let r = rasterize(&d, vp, 32, 32);
        let m = measure(&d, vp, &r, None, 3, 3);
        let mut store = EvidenceStore::default();
        store.record(&d, "加大山", &m, (3, 3));
        assert_eq!(store.for_revision(7).unwrap().intent, "加大山");
        assert!(store.for_revision(6).is_none());
    }
    #[test]
    fn palette_and_worst_ties_keep_a_fixed_order() {
        let d = Document::new();
        let vp = Viewport::of(&d, 0.0);
        // 六色面积相同：占比平局时按 RGB 升序，不依赖 HashMap 迭代序
        let colors = [[0u8, 0, 0], [8, 0, 0], [16, 0, 0], [24, 0, 0], [32, 0, 0], [40, 0, 0]];
        let mut r = Raster { w: 6, h: 2, px: Vec::new() };
        for _ in 0..2 { r.px.extend_from_slice(&colors); }
        let m = measure(&d, vp, &r, None, 6, 2);
        let got: Vec<[u8; 3]> = m.palette.iter().map(|p| p.0).collect();
        assert_eq!(got, colors.to_vec(), "平局主色应按 RGB 升序：{:?}", m.palette);
        for p in &m.palette { assert!((p.1 - 1.0 / 6.0).abs() < 1e-12, "{:?}", p); }
        // 无参考时各格误差同为 0：最差格按 row、再 col
        let cells: Vec<(usize, usize)> = m.worst_cells.iter().map(|c| (c.col, c.row)).collect();
        let mut expect = Vec::new();
        for row in 0..2 { for col in 0..6 { expect.push((col, row)); } }
        expect.truncate(10);
        assert_eq!(cells, expect, "平局最差格应按 row、col：{:?}", m.worst_cells);
        let again = measure(&d, vp, &r, None, 6, 2);
        assert_eq!(m.palette, again.palette);
        assert_eq!(cells, again.worst_cells.iter().map(|c| (c.col, c.row)).collect::<Vec<_>>());
    }
}
