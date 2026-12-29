//! 真人笔迹识别评测：Google Quick, Draw! 抽样（CC BY 4.0，见 tools/fetch_human_strokes.py）。
//! 看明细：INKFORGE_HUMAN=文件 cargo test -p draft --test human -- --nocapture
use draft::Draft;
use ink_core::json::{self, J};
use ink_core::{Point, Stroke, Tool};
use std::collections::BTreeMap;

#[test]
fn human_strokes_are_recognized() {
    let custom = std::env::var("INKFORGE_HUMAN").ok().map(|p| std::fs::read_to_string(p).unwrap());
    let root = json::parse(custom.as_deref().unwrap_or(include_str!("../../../examples/human/quickdraw.json"))).unwrap();
    let nums = |j: &J| j.arr().unwrap().iter().map(|x| x.num().unwrap()).collect::<Vec<f64>>();
    let samples = root.get("samples").unwrap().arr().unwrap();
    assert!(samples.len() >= 30);
    let mut by: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
    let mut miss: BTreeMap<String, usize> = BTreeMap::new();
    for (k, s) in samples.iter().enumerate() {
        let word = s.get("word").unwrap().str().unwrap();
        let want: Vec<&str> = s.get("want").unwrap().arr().unwrap().iter().map(|x| x.str().unwrap()).collect();
        let strokes: Vec<Stroke> = s.get("drawing").unwrap().arr().unwrap().iter().enumerate().map(|(i, d)| {
            let d = d.arr().unwrap();
            let (x, y, t) = (nums(&d[0]), nums(&d[1]), nums(&d[2]));
            Stroke { id: i as u64 + 1, tool: Tool::Pen, points: (0..x.len()).map(|q| Point::new(x[q], y[q], t[q] as u64, 0.5)).collect() }
        }).collect();
        // 按主图元计分；被拆成多块时算失败
        let got = match Draft::build(&strokes, None) {
            Err(_) => "none".to_string(),
            Ok(d) => {
                let dg = |b: [f64; 4]| (b[2] - b[0]).hypot(b[3] - b[1]);
                let mut v: Vec<_> = d.prims.iter().collect();
                v.sort_by(|a, b| dg(b.bbox).total_cmp(&dg(a.bbox)));
                if v.len() > 1 && dg(v[1].bbox) > 0.35 * dg(v[0].bbox) { "split".into() } else { v[0].fit.shape.kind().into() }
            }
        };
        let e = by.entry(word).or_default();
        e.1 += 1;
        if want.contains(&got.as_str()) { e.0 += 1; } else {
            *miss.entry(format!("{}→{}", word, got)).or_default() += 1;
            if custom.is_some() { eprintln!("MISS {} {}", k, got); }
        }
    }
    let hit: usize = by.values().map(|x| x.0).sum();
    eprintln!("真人笔迹 {}/{} {:?} {:?}", hit, samples.len(), by, miss);
    // 这是防退化的门槛：当前 54/75，其中直线、圆、三角形、方形 51/60
    if custom.is_none() {
        assert!(hit >= 52, "真人笔迹 {}/{} {:?}", hit, samples.len(), miss);
        let basic: usize = by.iter().filter(|(w, _)| **w != "hexagon").map(|(_, x)| x.0).sum();
        assert!(basic >= 49, "{:?}", miss);
    }
}
