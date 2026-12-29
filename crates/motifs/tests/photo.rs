//! 照片主体 → 模板素材
use motifs::photo::{self, PhotoOptions};
use motifs::{Class, Facing, Shape, Style};

/// 带光照渐变和细噪点的“木箱”：箱身偏红，中间一条蓝带，左上角飘着碎屑
fn photo(cut: bool) -> (Vec<u8>, usize, usize) {
    let (w, h) = (200usize, 160usize);
    let mut v = vec![0u8; w * h * 4];
    let mut seed = 7u32;
    for y in 0..h { for x in 0..w {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let n = ((seed >> 24) % 50) as f64 - 25.0;
        let inside = (50..150).contains(&x) && (30..140).contains(&y);
        let crumb = (10..13).contains(&x) && (10..13).contains(&y);
        let light = 1.0 - 0.25 * (x as f64 - 50.0).max(0.0) / 100.0;
        let c = if (80..95).contains(&y) { [40.0, 70.0, 180.0] } else { [200.0, 60.0, 50.0] };
        let px: [u8; 4] = if inside || crumb { let k = |i: usize| (c[i] * light + n).clamp(0.0, 255.0) as u8; [k(0), k(1), k(2), 255] }
            else if cut { [0; 4] } else { let g = (170.0 + 40.0 * y as f64 / h as f64) as u8; [g, g, (g as u32 - 10) as u8, 255] };
        v[(y * w + x) * 4..][..4].copy_from_slice(&px);
    } }
    (v, w, h)
}

fn paths(d: &motifs::MotifDef) -> usize { d.parts.iter().map(|p| if let Shape::Cubic { d, .. } = &p.part.shape { d.matches('M').count() } else { 0 }).sum() }

#[test]
fn texture_and_lighting_collapse_into_clean_blocks() {
    let (v, w, h) = photo(true);
    let o = PhotoOptions { colors: 5, simplify: 0.6, ..Default::default() };
    let m = photo::build(&v, w, h, "木箱", &o).unwrap();
    assert_eq!(m.colors.len(), 2, "{:?}", m.colors);
    assert!(paths(&m.def) <= 4, "{}", paths(&m.def));
    assert_eq!(m.def.to_json(), photo::build(&v, w, h, "木箱", &o).unwrap().def.to_json(), "结果确定");
    // 碎屑被去掉：内容宽高比应是 100:110
    motifs::register(m.def.clone()).unwrap();
    let b = motifs::content_bbox("木箱", &motifs::Frame { x0: 0.0, y0: 0.0, x1: 1.0, y1: 1.0 }).unwrap();
    assert!(((b[2] - b[0]) / (b[3] - b[1]) - 100.0 / 110.0).abs() < 0.06, "{:?}", b);
    assert!(motifs::check_params("木箱(mirror=1, scale=0.8, primary=红)").is_empty());
}

#[test]
fn material_keeps_editing_information() {
    let (v, w, h) = photo(true);
    let o = PhotoOptions { colors: 2, aliases: vec!["箱子".into()], height: Some(0.5), class: Class::Character, faces: Facing::Left, outline: false, shadow: false, ..Default::default() };
    let d = photo::build(&v, w, h, "阿木", &o).unwrap().def;
    assert_eq!(d.keywords, vec!["阿木", "箱子"]);
    assert_eq!((d.height, d.class, d.faces), (Some(0.5), Some(Class::Character), Some(Facing::Left)));
    assert!(d.parts.iter().all(|p| !p.part.style.is_cast_shadow() && matches!(p.part.style, Style::Fill { line: false, .. })));
}

#[test]
fn plain_background_fallback_and_empty_input() {
    let (v, w, h) = photo(false);
    let m = photo::plain_mask(&v, w, h);
    assert!(m[80 * w + 100] && !m[5 * w + 190] && !m[155 * w + 60]);
    assert!(photo::build(&vec![0; 64 * 64 * 4], 64, 64, "空", &Default::default()).is_err());
    assert!(photo::build(&[1, 2, 3], 64, 64, "坏", &Default::default()).is_err());
}
