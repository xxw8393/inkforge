//! pipeline: 接在 demo 之后，串起 P4 证据闭环 → P5 约束/特征树 → P6 3D 挤出与 orbit。

use crate::demo;
use commands::Batch;
use evidence::{diff_heatmap, measure, preview_svg, rasterize, write_ppm, EvidenceStore, Viewport};
use ink_core::{Document, Element};
use kernels::solver::{solve, Constraint, SketchState};
use kernels::tree::FeatureTree;
use mesh3d::{extrude, obj, orbit, stl_ascii, write_orbit};
use std::fmt::Write as _;

fn jitter(v: f64, k: usize) -> f64 { v + ((k * 37 % 13) as f64 - 6.0) * 0.22 }

pub fn run(out: &str) -> Result<(), String> {
    std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
    // 先跑完整 demo 链路，拿到"细化后"的 Document
    let doc: Document = demo(out)?;
    let mut rep = String::from("inkforge pipeline 报告（P4 证据 → P5 约束/特征树 → P6 3D）\n========================================\n");

    // ---------- P4 证据闭环 ----------
    let vp = Viewport::of(&doc, 20.0);
    let cur = rasterize(&doc, vp, 160, 160);
    // 参考图 = 种子定型后的场景（去掉模型推测对象），用于量化细化是否跑偏
    let mut reference_doc = doc.clone();
    reference_doc.objects.retain(|_, o| o.origin != ink_core::Origin::ModelGuess);
    let reference = rasterize(&reference_doc, vp, 160, 160);
    let m = measure(&doc, vp, &cur, Some(&reference), 6, 8);
    let heat = diff_heatmap(&cur, &reference);
    write_ppm(&cur, &format!("{}/evidence-current.ppm", out)).map_err(|e| e.to_string())?;
    write_ppm(&reference, &format!("{}/evidence-reference.ppm", out)).map_err(|e| e.to_string())?;
    write_ppm(&heat, &format!("{}/evidence-diff.ppm", out)).map_err(|e| e.to_string())?;
    std::fs::write(format!("{}/evidence-preview.svg", out), preview_svg(&doc, vp, 6, 8))
        .map_err(|e| e.to_string())?;
    let mut store = EvidenceStore::default();
    let ev = store.record(&doc, "在兔子后面加大山和树林，保持已有对象不动", &m, (6, 8));
    writeln!(rep, "[P4] 证据绑定 revision={}：error={:.5}，最差单元={:?}，主色 bins={}，采样点=40，扫描分段={}",
             ev.revision, m.error, m.worst_cells.iter().take(3).map(|c| (c.col, c.row)).collect::<Vec<_>>(),
             m.palette.len(), m.scan.len()).unwrap();
    writeln!(rep, "     产物：evidence-current.ppm / evidence-reference.ppm / evidence-diff.ppm / evidence-preview.svg").unwrap();
    assert!(store.for_revision(ev.revision).is_some());

    // ---------- P5 约束求解 ----------
    let rect = doc.objects.values().find_map(|o| match &o.element {
        Element::Rect { corners } => Some(*corners), _ => None,
    });
    let mut solve_note = String::from("未找到矩形轮廓，跳过");
    if let Some(c) = rect {
        let mut s = SketchState::new(c.iter().enumerate().map(|(k, &(x, y))| (jitter(x, k), jitter(y, k + 2))).collect());
        s.fix(0);
        let d = ((c[0].0 - c[1].0).powi(2) + (c[0].1 - c[1].1).powi(2)).sqrt();
        let d2 = ((c[1].0 - c[2].0).powi(2) + (c[1].1 - c[2].1).powi(2)).sqrt();
        let cs = vec![
            Constraint::Parallel { a: 0, b: 1, c: 3, d: 2 },
            Constraint::Perpendicular { a: 0, b: 1, c: 1, d: 2 },
            Constraint::EqualLength { a: 0, b: 1, c: 3, d: 2 },
            Constraint::Distance { a: 0, b: 1, d },
            Constraint::Distance { a: 1, b: 2, d: d2 },
        ];
        let before = kernels::solver::residuals(&s, &cs);
        let r0 = (before.iter().map(|x| x * x).sum::<f64>() / before.len() as f64).sqrt();
        let r = solve(&mut s, &cs);
        solve_note = format!("抖动后 rms={:.5} → 求解 {:.2e}：{:?}，iter={}，dof={}，rank={}/残差 {}",
                             r0, r.rms, r.status, r.iterations, r.dof, r.rank, r.residual_count);
    }
    writeln!(rep, "[P5a] 约束求解：{}", solve_note).unwrap();

    // ---------- P5 特征树 ----------
    let mut tree = FeatureTree::from_document(&doc, "thickness");
    let r1 = tree.rebuild();
    let v1 = tree.extrude_depth(&r1.evaluated).unwrap_or(0.0);
    tree.set_param("base_length", "130");
    let r2 = tree.rebuild();
    let v2 = tree.extrude_depth(&r2.evaluated).unwrap_or(0.0);
    // 制造一次参数失效，验证"标记失效但保留其余模型"
    tree.set_param("thickness", "99999");
    let r3 = tree.rebuild();
    tree.set_param("thickness", "base_length * 0.08");
    let r4 = tree.rebuild();
    writeln!(rep, "[P5b] 特征树：{}，重算 {} 个特征；base_length 100→130 使挤出深度 {:.2}→{:.2}；失效场景 valid={} failed={}，恢复后 valid={}",
             r1.revision_note, r2.recomputed.len(), v1, v2, r3.valid.len(), r3.failed.len(), r4.valid.len()).unwrap();

    // ---------- P6 3D 挤出与 orbit ----------
    let ps = kernels::profiles(&doc);
    let depth = r4.evaluated.get("thickness").copied().unwrap_or(10.4);
    if let Some((_, profile)) = ps.first() {
        let mesh = extrude(profile, depth);
        std::fs::write(format!("{}/model.stl", out), stl_ascii(&mesh, "inkforge")).map_err(|e| e.to_string())?;
        std::fs::write(format!("{}/model.obj", out), obj(&mesh)).map_err(|e| e.to_string())?;
        write_orbit(&mesh, &format!("{}/orbit-iso.ppm", out), 200, 200, 0.8, 0.6).map_err(|e| e.to_string())?;
        write_orbit(&mesh, &format!("{}/orbit-front.ppm", out), 200, 200, 0.0, 0.0).map_err(|e| e.to_string())?;
        write_orbit(&mesh, &format!("{}/orbit-top.ppm", out), 200, 200, 0.8, 1.45).map_err(|e| e.to_string())?;
        let iso = orbit(&mesh, 200, 200, 0.8, 0.6);
        let visible = iso.px.iter().filter(|c| c[2] < 230 && c[0] < 220).count();
        writeln!(rep, "[P6] 3D 挤出：轮廓 {} 点，depth={:.2}mm，{} 三角面，有向体积={:.1}mm³，iso 视图可见像素={}",
                 profile.len(), depth, mesh.triangle_count(), mesh.signed_volume().abs(), visible).unwrap();
        writeln!(rep, "     产物：model.stl / model.obj / orbit-iso.ppm / orbit-front.ppm / orbit-top.ppm").unwrap();
    } else {
        writeln!(rep, "[P6] 无闭合轮廓，跳过挤出").unwrap();
    }

    // ---------- 外部 provider 批次回归 ----------
    let sample = std::fs::read_to_string("examples/provider-batch.json")
        .unwrap_or_else(|_| include_str!("../../../examples/provider-batch.json").to_string());
    if !sample.is_empty() {
        let b = Batch::from_json(&sample).ok();
        writeln!(rep, "[回归] 外部 provider 命令批次可解析={}", b.is_some()).unwrap();
    }
    std::fs::write(format!("{}/pipeline-report.txt", out), &rep).map_err(|e| e.to_string())?;
    print!("{}", rep);
    Ok(())
}
