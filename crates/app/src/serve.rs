//! serve: MCP 风格 stdio JSON-RPC 桥，让外部 agent 真的能驱动软件。
//! 工具：inspect / apply / sketch / generate / measure / deliver / undo / export。
//! 写操作全部走原子批次、契约校验与审计；模型只提供"程序"，不直接碰状态。

use commands::json::{parse, quote, J};
use commands::{Batch, Executor};
use evidence::{measure, rasterize, Viewport};
use exporters::drawing::{drawing_svg, first_profile};
use ink_core::Document;
use mesh3d::audit::{audit, Verdict};
use mesh3d::step::{solid_from_profile, to_step, verify_roundtrip};
use render::RenderOptions;
use providers::localgen::LocalGenProvider;
use providers::{state_summary_with_recall, LlmProvider};
use std::io::{self, BufRead, Write};

fn out_dir() -> String {
    std::env::var("INKFORGE_OUT").unwrap_or_else(|_| "output".into())
}

const TOOLS: &[&str] = &[
    "inkforge_inspect", "inkforge_prompt", "inkforge_apply", "inkforge_sketch", "inkforge_recognize", "inkforge_generate",
    "inkforge_displaylist", "inkforge_measure", "inkforge_csg", "inkforge_hull", "inkforge_render", "inkforge_effect", "inkforge_sphere", "inkforge_verify", "inkforge_deliver", "inkforge_undo", "inkforge_export",
    "inkforge_motifs", "inkforge_vectorize", "inkforge_motif_preview", "inkforge_draft", "inkforge_refine",
];

fn result(id: &str, text: &str) -> String {
    let mut s = String::from("{\"jsonrpc\":\"2.0\",\"id\":");
    s.push_str(id);
    s.push_str(",\"result\":{\"content\":[{\"type\":\"text\",\"text\":");
    s.push_str(&quote(text));
    s.push_str("}]}}");
    s
}
fn error(id: &str, code: i32, msg: &str) -> String {
    let mut s = String::from("{\"jsonrpc\":\"2.0\",\"id\":");
    s.push_str(id);
    s.push_str(",\"error\":{\"code\":");
    s.push_str(&code.to_string());
    s.push_str(",\"message\":");
    s.push_str(&quote(msg));
    s.push_str("}}");
    s
}
fn doc_of(t: &str) -> Option<(&'static str, &'static str)> {
    match t {
        "inkforge_draft" => Some(("把手绘笔迹整理成带编号的草图底稿，返回摘要和写解释单的规则",
            r#"{"ink":{"type":["object","string"],"description":"Ink JSON，含 strokes"},"path":{"type":"string","description":"或 Ink JSON 文件路径"},"intent":{"type":"string"},"full":{"type":"boolean","description":"附带完整 draft.json"}}"#)),
        "inkforge_refine" => Some(("按解释单把最近的底稿细化成成品并替换当前场景；不合格时返回原因供修改",
            r#"{"plan":{"type":["object","string"],"description":"解释单；省略则由本地解释器生成"},"intent":{"type":"string"},"labels":{"type":"object","description":"钉死的解释，如 {\"g2\":\"毛驴\",\"g3\":\"keep:板\"}"},"ink":{"type":["object","string"]},"path":{"type":"string"},"replace":{"type":"boolean","description":"当前场景有细化之外的内容时须为 true 才覆盖，可撤销"}}"#)),
        _ => None,
    }
}

/// 参数可以是 JSON 对象，也可以是 JSON 文本
fn json_arg(a: &J, k: &str) -> Option<String> {
    match a.get(k)? { J::Str(s) => Some(s.clone()), J::Null => None, o => Some(o.dump()) }
}

fn draft_arg(a: &J) -> Result<Option<(draft::Draft, String)>, String> {
    let intent = a.get("intent").and_then(|x| x.str()).unwrap_or("").to_string();
    let text = match (json_arg(a, "ink"), a.get("path").and_then(|x| x.str())) {
        (Some(t), _) => t,
        (None, Some(p)) => std::fs::read_to_string(p).map_err(|e| format!("{}：{}", p, e))?,
        _ => return Ok(None),
    };
    Ok(Some((draft::Draft::parse(&text)?, intent)))
}

fn tool_desc() -> String {
    let items: Vec<String> = TOOLS.iter().map(|t| {
        if let Some((desc, props)) = doc_of(t) {
            return format!("{{\"name\":{},\"description\":{},\"inputSchema\":{{\"type\":\"object\",\"properties\":{}}}}}", quote(t), quote(desc), props);
        }
        let mut s = String::from("{\"name\":");
        s.push_str(&quote(t));
        s.push_str(",\"description\":");
        s.push_str(&quote(t));
        s.push_str(",\"inputSchema\":{\"type\":\"object\",\"properties\":{}}}");
        s
    }).collect();
    let mut s = String::from("{\"tools\":[");
    s.push_str(&items.join(","));
    s.push_str("]}");
    s
}

struct Ctx { doc: Document, ex: Executor, last_downgrade: usize, motif_dir: Option<std::path::PathBuf>, draft: Option<(draft::Draft, String)> }

fn inspect(c: &Ctx) -> String {
    let mut ids: Vec<_> = c.doc.objects.keys().copied().collect(); ids.sort_unstable();
    let objs: Vec<String> = ids.iter().map(|id| {
        let o = &c.doc.objects[id];
        let name = c.doc.names.iter().find(|(_, v)| **v == *id).map(|(k, _)| quote(k)).unwrap_or_else(|| "null".into());
        format!("{{\"id\":{},\"name\":{},\"kind\":\"{}\",\"layer\":\"{}\",\"role\":\"{}\",\"origin\":\"{:?}\",\"confidence\":{:.2},\"locked\":{},\"has_paint\":{}}}",
                id, name, o.element.kind(), o.layer, c.doc.role_of(&o.layer).as_str(),
                o.origin, o.confidence, o.locked, o.paint.is_some())
    }).collect();
    let regs: Vec<String> = c.doc.regions.iter().map(|(n, b)|
        format!("{{\"name\":\"{}\",\"bbox\":[{:.1},{:.1},{:.1},{:.1}]}}",
                n, b.min_x, b.min_y, b.max_x, b.max_y)).collect();
    let rels: Vec<String> = c.doc.relations.iter()
        .map(|r| format!("{{\"tag\":{},\"rel\":{}}}", quote(&r.tag), r.json)).collect();
    let ops = exporters::ir::build_display_list(&c.doc, exporters::Theme::Delivery, ink_core::RenderPurpose::Delivery, false);
    let parts: Vec<String> = c.doc.regions.iter().map(|(n, b)| {
        let sel = exporters::region_edit::partition_by_region(&ops, *b);
        format!("{{\"name\":{},\"editable\":[{}],\"locked\":[{}]}}",
            quote(n),
            sel.editable_ids.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(","),
            sel.locked_ids.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(","))
    }).collect();
    format!("{{\"revision\":{},\"layers\":{},\"regions\":[{}],\"objects\":[{}],\"relations\":[{}],\"region_edit\":[{}],\"downgrade_total\":{},\"audit\":{}}}",
        c.doc.revision, quote(&c.doc.layers.join(",")), regs.join(","), objs.join(","), rels.join(","),
        parts.join(","), c.last_downgrade, c.doc.audit.len())
}

fn labels(c: &Ctx) -> Vec<(u64, String)> {
    c.doc.objects.values().map(|o| (o.id, match &o.element {
        ink_core::Element::SemanticInstance { label, .. } => label.clone(),
        e => e.kind().into(),
    })).collect()
}

fn call(c: &mut Ctx, name: &str, args: Option<&J>) -> Result<String, String> {
    let out = out_dir();
    match name {
        "inkforge_inspect" => Ok(inspect(c)),
        "inkforge_apply" => {
            let text = args.and_then(|a| a.get("batch")).and_then(|b| b.str())
                .ok_or("缺 batch 参数（命令批次 JSON 文本）")?;
            let b = Batch::from_json(text).map_err(|e| e.to_string())?;
            let before = c.doc.motif_defs.clone();
            match c.ex.apply(&mut c.doc, &b) {
                Ok(r) => {
                    let saved = crate::library::save_changed(c.motif_dir.as_deref(), &before, &c.doc.motif_defs);
                    Ok(format!("{{\"ok\":true,\"revision\":{},\"changed\":[{}],\"escalated\":{},\"notes\":[{}],\"saved_motifs\":[{}]}}",
                        r.revision, r.changed_objects.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(","), r.escalated,
                        r.notes.iter().map(|n| quote(n)).collect::<Vec<_>>().join(","),
                        saved.iter().map(|p| quote(p)).collect::<Vec<_>>().join(",")))
                }
                Err(e) => Ok(format!("{{\"ok\":false,\"rejected\":{}}}", quote(&e.to_string()))),
            }
        }
        "inkforge_sketch" => {
            let ink = args.and_then(|a| a.get("ink")).and_then(|b| b.str())
                .ok_or("缺 ink 参数（画布导出的 Ink JSON 文本）")?;
            match crate::sketch_from_text(&mut c.doc, &c.ex, ink) {
                Ok(n) => Ok(format!("{{\"ok\":true,\"geometric_primitives\":{},\"revision\":{}}}", n, c.doc.revision)),
                Err(e) => Ok(format!("{{\"ok\":false,\"error\":{}}}", quote(&e))),
            }
        }
        "inkforge_draft" => inkforge_draft(c, args.unwrap_or(&J::Null), &out),
        "inkforge_refine" => inkforge_refine(c, args.unwrap_or(&J::Null), &out),
        "inkforge_recognize" => {
            let ink = args.and_then(|a| a.get("ink")).and_then(|b| b.str())
                .ok_or("缺 ink 参数（Ink JSON 文本）")?;
            let root = parse(ink).map_err(|e| e.to_string())?;
            let arr = root.get("strokes").and_then(|x| x.arr()).ok_or("缺 strokes")?;
            let mut strokes: Vec<ink_core::Stroke> = Vec::new();
            for (k, s) in arr.iter().enumerate() {
                let pts: Vec<ink_core::Point> = s.get("points").and_then(|x| x.arr()).unwrap_or(&[])
                    .iter().map(|q| {
                        let f = |n: &str| q.get(n).and_then(|v| v.num()).unwrap_or(0.0);
                        ink_core::Point::new(f("x"), f("y"), f("t") as u64, f("pressure") as f32)
                    }).collect();
                if pts.len() >= 2 {
                    strokes.push(ink_core::Stroke {
                        id: s.get("id").and_then(|x| x.num()).unwrap_or(k as f64 + 1.0) as u64,
                        tool: ink_core::Tool::Pen, points: pts,
                    });
                }
            }
            let router = recognizers::Router::default();
            let cs = router.route_text(&strokes);
            let items: Vec<String> = cs.iter().map(|c| format!(
                "{{\"value\":{},\"confidence\":{:.3},\"origin\":\"{:?}\",\"explanation\":{}}}",
                quote(&c.value), c.confidence, c.origin, quote(&c.explanation))).collect();
            Ok(format!("{{\"strokes\":{},\"candidates\":[{}]}}", strokes.len(), items.join(",")))
        }
        "inkforge_generate" => {
            let intent = args.and_then(|a| a.get("intent")).and_then(|b| b.str())
                .ok_or("缺 intent 参数")?;
            let regs: Vec<(String, (f64, f64, f64, f64))> = c.doc.regions.iter()
                .map(|(n, b)| (n.clone(), (b.min_x, b.min_y, b.max_x, b.max_y))).collect();
            let state = state_summary_with_recall(c.doc.revision, &c.doc.layers, &labels(c), &regs, intent);
            let batch = LocalGenProvider::default().plan(intent, &state)
                .map_err(|e| format!("局部生成失败：{:?}", e))?;
            let b = Batch::from_json(&batch).map_err(|e| e.to_string())?;
            match c.ex.apply(&mut c.doc, &b) {
                Ok(r) => Ok(format!("{{\"ok\":true,\"provider\":\"localgen\",\"revision\":{},\"generated\":{},\"escalated\":{}}}",
                    r.revision, r.changed_objects.len(), r.escalated)),
                Err(e) => Ok(format!("{{\"ok\":false,\"rejected\":{}}}", quote(&e.to_string()))),
            }
        }
        "inkforge_displaylist" => {
            let text = args.and_then(|a| a.get("text")).and_then(|b| b.str())
                .ok_or("缺 text 参数（DisplayList IR JSON）")?;
            let (batch, rep) = crate::displaylist::to_batch(text)?;
            let b = Batch::from_json(&batch).map_err(|e| e.to_string())?;
            match c.ex.apply(&mut c.doc, &b) {
                Ok(r) => {
                    c.last_downgrade = rep.total();
                    Ok(format!("{{\"ok\":true,\"revision\":{},\"objects\":{},\"downgrade\":{}}}",
                        r.revision, r.changed_objects.len(), crate::displaylist::report_json(&rep)))
                }
                Err(e) => Ok(format!("{{\"ok\":false,\"rejected\":{}}}", quote(&e.to_string()))),
            }
        }
        "inkforge_measure" => {
            let vp = Viewport::of(&c.doc, 20.0);
            let r = rasterize(&c.doc, vp, 96, 96);
            let m = measure(&c.doc, vp, &r, None, 6, 8);
            Ok(format!("{{\"revision\":{},\"error\":{:.5},\"worst\":{},\"palette_bins\":{},\"samples\":{},\"scan_segments\":{}}}",
                m.revision, m.error,
                quote(&m.worst_cells.iter().take(3).map(|c| format!("({},{})", c.col, c.row)).collect::<Vec<_>>().join(",")),
                m.palette.len(), m.sample_points.len(), m.scan.len()))
        }
        "inkforge_csg" => {
            let op = args.and_then(|a| a.get("op")).and_then(|x| x.str()).unwrap_or("difference");
            let name = args.and_then(|a| a.get("name")).and_then(|x| x.str()).unwrap_or("csg_part");
            let size = args.and_then(|a| a.get("size")).and_then(|x| x.num()).unwrap_or(100.0);
            let r = args.and_then(|a| a.get("radius")).and_then(|x| x.num()).unwrap_or(20.0);
            use mesh3d::csg::{box_planes, CsgSolid, Plane, prism_planes};
            let base = box_planes(size, size, size * 0.3);
            let solid = match op {
                "chamfer" => CsgSolid::chamfer(&base, Plane::new([1., 1., 0.], size * 1.4)),
                "intersect" => CsgSolid::intersect(&base, &prism_planes(size/2., size/2., r*2., 8, -1., size)),
                "union" => CsgSolid::union(&base, &box_planes(size*0.3, size*0.3, size*0.6)),
                _ => CsgSolid::difference(&base, &prism_planes(size/2., size/2., r, 8, -1., size)),
            };
            let brep = solid.to_brep(name);
            let text = to_step(&brep);
            let v = verify_roundtrip(&text, brep.volume(), brep.faces.len());
            let planes: Vec<Vec<mesh3d::csg::Plane>> = solid.blocks.iter().map(|b| b.planes.clone()).collect();
            let a = audit(&brep.faces, &planes, [-10., -10., -10.], [size + 10., size + 10., size + 10.],
                          40000, 17, 0.03);
            if matches!(a.verdict, Verdict::Fail { .. }) {
                return Ok(format!("{{\"ok\":false,\"blocked_by\":\"geometry-audit\",\"op\":{},\"verdict\":\"Fail\",\"brep_volume\":{:.2},\"oracle_volume\":{:.2},\"relative_error\":{:.4},\"detail\":\"引擎自检未通过，已阻断 STEP/STL 交付\"}}",
                    quote(op), a.brep_volume, a.oracle_volume,
                    match a.verdict { Verdict::Fail { relative_error, .. } => relative_error, _ => 0.0 }));
            }
            std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
            std::fs::write(format!("{}/{}.step", out, name), &text).map_err(|e| e.to_string())?;
            std::fs::write(format!("{}/{}.stl", out, name), solid.to_stl(name)).map_err(|e| e.to_string())?;
            Ok(format!("{{\"ok\":true,\"op\":{},\"note\":{},\"blocks\":{},\"faces\":{},\"volume\":{:.2},\"status\":\"{:?}\",\"audit\":\"{:?}\",\"audit_error\":{:.4},\"relative_error\":{:.2e},\"file\":\"{}.step\"}}",
                quote(op), quote(&solid.note), solid.blocks.len(), brep.faces.len(),
                v.readback_volume, v.status, a.verdict,
                match a.verdict { Verdict::Pass { relative_error } | Verdict::Fail { relative_error, .. } => relative_error, Verdict::Unknown => -1.0 },
                v.relative_error, name))
        }
        "inkforge_hull" => {
            use mesh3d::loft::{loft_hull_mesh, mesh_to_brep, topology_check, HullSpec};
            let def = HullSpec::default();
            let name = args.and_then(|a| a.get("name")).and_then(|x| x.str()).unwrap_or(&def.name);
            let spec = HullSpec {
                name: name.into(),
                length: args.and_then(|a| a.get("length")).and_then(|x| x.num()).unwrap_or(def.length),
                beam: args.and_then(|a| a.get("beam")).and_then(|x| x.num()).unwrap_or(def.beam),
                depth: args.and_then(|a| a.get("depth")).and_then(|x| x.num()).unwrap_or(def.depth),
                thickness: args.and_then(|a| a.get("thickness")).and_then(|x| x.num()).unwrap_or(def.thickness),
                stations: args.and_then(|a| a.get("stations")).and_then(|x| x.num()).unwrap_or(def.stations as f64) as usize,
                profile_samples: args.and_then(|a| a.get("profile_samples")).and_then(|x| x.num()).unwrap_or(def.profile_samples as f64) as usize,
            };
            let mesh = loft_hull_mesh(&spec);
            let topo = topology_check(&mesh);
            if !topo.watertight {
                return Ok(format!("{{\"ok\":false,\"blocked_by\":\"topology-check\",\"topology\":{}}}", topo.to_json()));
            }
            let brep = mesh_to_brep(&mesh, &spec.name);
            let step_text = to_step(&brep);
            let v = verify_roundtrip(&step_text, brep.volume(), brep.faces.len());
            std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
            std::fs::write(format!("{}/{}.step", out, spec.name), &step_text).map_err(|e| e.to_string())?;
            std::fs::write(format!("{}/{}.stl", out, spec.name), mesh3d::stl_ascii(&mesh, &spec.name)).map_err(|e| e.to_string())?;
            std::fs::write(format!("{}/{}.obj", out, spec.name), mesh3d::obj(&mesh)).map_err(|e| e.to_string())?;
            let _ = mesh3d::write_orbit(&mesh, &format!("{}/{}-iso.ppm", out, spec.name), 480, 320, -0.78, 0.55);
            let _ = mesh3d::write_orbit(&mesh, &format!("{}/{}-front.ppm", out, spec.name), 480, 320, -std::f64::consts::FRAC_PI_2, 0.0);
            let _ = mesh3d::write_orbit(&mesh, &format!("{}/{}-top.ppm", out, spec.name), 480, 320, -std::f64::consts::FRAC_PI_2, 1.50);
            Ok(format!("{{\"ok\":true,\"name\":{},\"step_status\":\"{:?}\",\"relative_error\":{:.2e},\"step_bytes\":{},\"topology\":{},\"files\":[\"{}.step\",\"{}.stl\",\"{}.obj\",\"{}-iso.ppm\"]}}",
                quote(&spec.name), v.status, v.relative_error, step_text.len(), topo.to_json(), spec.name, spec.name, spec.name, spec.name))
        }
        "inkforge_render" => {
            let w = args.and_then(|a| a.get("width")).and_then(|x| x.num()).unwrap_or(512.0) as u32;
            let h = args.and_then(|a| a.get("height")).and_then(|x| x.num()).unwrap_or(512.0) as u32;
            let stem = args.and_then(|a| a.get("name")).and_then(|x| x.str()).unwrap_or("agent-render");
            let opts = RenderOptions { width: w.min(4096), height: h.min(4096), ..RenderOptions::default() };
            let (ok, _) = render::determinism_check(&c.doc, &opts)?;
            let (file, bytes, backend) = render::render_to_file(&c.doc, &opts, &out, stem)?;
            Ok(format!("{{\"ok\":true,\"revision\":{},\"backend\":{},\"file\":{},\"bytes\":{},\"render_closed_loop\":{}}}",
                c.doc.revision, quote(backend), quote(&file), bytes, ok))
        }
        "inkforge_effect" => {
            #[cfg(feature = "resvg")]
            {
                let w = args.and_then(|a| a.get("width")).and_then(|x| x.num()).unwrap_or(900.0) as u32;
                let h = args.and_then(|a| a.get("height")).and_then(|x| x.num()).unwrap_or(640.0) as u32;
                let name = args.and_then(|a| a.get("name")).and_then(|x| x.str()).unwrap_or("effect");
                let svg = exporters::svg(&c.doc);
                let vp = Viewport::of(&c.doc, 20.0);
                let rgba = render::resvg::render_svg_text(&svg, w.min(2048), h.min(2048), &vp)?;
                let (ww, hh) = (w.min(2048) as usize, h.min(2048) as usize);
                let png = render::resvg::encode_png(&rgba, ww as u32, hh as u32)?;
                std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
                let file = format!("{}/{}.png", out, name);
                std::fs::write(&file, &png).map_err(|e| e.to_string())?;
                let rep = render::resvg::verify_roundtrip_with_downgrade(
                    &c.doc, vp,
                    &RenderOptions { width: ww as u32, height: hh as u32, ..RenderOptions::default() },
                    c.last_downgrade,
                )?;
                Ok(format!("{{\"ok\":true,\"revision\":{},\"backend\":\"resvg\",\"file\":{},\"bytes\":{},\"svg_bytes\":{},\"objects\":{},\"dxf_lines\":{},\"traceability_ok\":{},\"consistent\":{},\"mismatch_ratio\":{:.5},\"gates\":{},\"aesthetics\":{}}}",
                    c.doc.revision, quote(&file), png.len(), svg.len(), c.doc.objects.len(),
                    rep.dxf_lines, rep.traceability_ok, rep.consistent, rep.mismatch_ratio, rep.gates.to_json(), rep.aesthetics.to_json()))
            }
            #[cfg(not(feature = "resvg"))]
            { Ok(r#"{"ok":false,"unavailable":"需以 --features resvg 编译"}"#.into()) }
        }
        "inkforge_sphere" => {
            #[cfg(feature = "skia")]
            {
                let size = args.and_then(|a| a.get("size")).and_then(|x| x.num()).unwrap_or(720.0) as u32;
                let sub = args.and_then(|a| a.get("subdivisions")).and_then(|x| x.num()).unwrap_or(2.0) as u32;
                let name = args.and_then(|a| a.get("name")).and_then(|x| x.str()).unwrap_or("triangle-sphere");
                let opts = render::tri_sphere::SphereOptions {
                    size: size.min(2048), subdivisions: sub.min(4), ..Default::default() };
                let (png, visible, total) = render::tri_sphere::render_png(&opts)?;
                std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
                let file = format!("{}/{}.png", out, name);
                std::fs::write(&file, &png).map_err(|e| e.to_string())?;
                let batch = render::tri_sphere::to_command_batch(1, 400.0, 400.0);
                std::fs::write(format!("{}/{}-batch.json", out, name), &batch).map_err(|e| e.to_string())?;
                Ok(format!("{{\"ok\":true,\"backend\":\"tiny-skia\",\"file\":{},\"bytes\":{},\"subdivisions\":{},\"total_triangles\":{},\"visible_triangles\":{},\"scene_batch\":\"{}-batch.json\"}}",
                    quote(&file), png.len(), opts.subdivisions, total, visible, name))
            }
            #[cfg(not(feature = "skia"))]
            { Ok(r#"{"ok":false,"unavailable":"需以 --features skia 编译"}"#.into()) }
        }
        "inkforge_verify" => {
            #[cfg(feature = "resvg")]
            {
                let w = args.and_then(|a| a.get("width")).and_then(|x| x.num()).unwrap_or(256.0) as u32;
                let h = args.and_then(|a| a.get("height")).and_then(|x| x.num()).unwrap_or(192.0) as u32;
                let opts = RenderOptions { width: w.min(2048), height: h.min(2048), ..RenderOptions::default() };
                let rep = render::resvg::verify_roundtrip_with_downgrade(
                    &c.doc, Viewport::of(&c.doc, 20.0), &opts, c.last_downgrade,
                )?;
                Ok(format!("{{\"ok\":{},\"revision\":{},\"svg_parsed\":{},\"svg_bytes\":{},\"ref_ink\":{:.5},\"svg_ink\":{:.5},\"mismatch_ratio\":{:.5},\"dxf_lines\":{},\"traceability_ok\":{},\"consistent\":{},\"gates\":{},\"aesthetics\":{},\"backend\":{}}}",
                    rep.svg_parsed, c.doc.revision, rep.svg_parsed, rep.svg_bytes,
                    rep.ref_ink_coverage, rep.svg_ink_coverage, rep.mismatch_ratio,
                    rep.dxf_lines, rep.traceability_ok, rep.consistent, rep.gates.to_json(), rep.aesthetics.to_json(), quote(rep.backend)))
            }
            #[cfg(not(feature = "resvg"))]
            { Ok(r#"{"ok":false,"unavailable":"需以 --features resvg 编译"}"#.into()) }
        }
        "inkforge_deliver" => {
            let profile = match first_profile(&c.doc) {
                Some(p) => p,
                None => return Ok(r#"{"ok":false,"skipped":"场景无可见闭合轮廓（参考层已剔除），跳过精确实体挤出；2D 交付不受影响"}"#.into()),
            };
            let depth = c.doc.parameters.params.get("thickness").map(|v| v.0)
                .or_else(|| c.doc.parameters.params.get("depth").map(|v| v.0))
                .unwrap_or(10.4);
            let name = args.and_then(|a| a.get("name")).and_then(|x| x.str()).unwrap_or("agent_part");
            let solid = solid_from_profile(&profile, depth, name);
            let step_text = to_step(&solid);
            let v = verify_roundtrip(&step_text, solid.volume(), solid.faces.len());
            std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
            std::fs::write(format!("{}/{}.step", out, name), &step_text).map_err(|e| e.to_string())?;
            let svg = drawing_svg(&c.doc, &profile, depth, name);
            std::fs::write(format!("{}/{}-drawing.svg", out, name), &svg).map_err(|e| e.to_string())?;
            let scene = exporters::scene_json(&c.doc);
            std::fs::write(format!("{}/{}-scene.json", out, name), &scene).map_err(|e| e.to_string())?;
            Ok(format!("{{\"ok\":true,\"status\":\"{:?}\",\"step_faces\":{},\"step_bytes\":{},\"volume\":{:.2},\"relative_error\":{:.2e},\"files\":[\"{}.step\",\"{}-drawing.svg\",\"{}-scene.json\"]}}",
                v.status, v.faces, step_text.len(), v.readback_volume, v.relative_error, name, name, name))
        }
        "inkforge_prompt" => {
            let kind = args.and_then(|a| a.get("kind")).and_then(|x| x.str()).unwrap_or("manifest");
            if kind == "manifest" {
                Ok(providers::prompts::prompt_manifest_json())
            } else if let Some(text) = providers::prompts::get_prompt(kind) {
                Ok(format!("{{\"version\":{},\"kind\":{},\"prompt\":{}}}",
                    quote(providers::prompts::PROMPT_VERSION), quote(kind), quote(text)))
            } else {
                Err(format!("未知 prompt 类型: {}（可选 manifest/plan/critique/repair/refine）", kind))
            }
        }
        "inkforge_motifs" => match args.and_then(|a| a.get("name")).and_then(|x| x.str()) {
            Some(n) => motifs::find(n).map(|d| d.to_json()).ok_or_else(|| format!("模板库里没有「{}」", n)),
            None => Ok(format!("{{\"motifs\":{}}}", crate::library::list_json())),
        },
        "inkforge_motif_preview" => {
            let labels: Vec<String> = args.and_then(|a| a.get("labels")).and_then(|x| x.arr())
                .map(|a| a.iter().filter_map(|v| v.str().map(String::from)).collect())
                .or_else(|| args.and_then(|a| a.get("label")).and_then(|x| x.str()).map(|s| vec![s.to_string()]))
                .ok_or("缺 labels（label 数组，如 [\"毛驴\", \"毛驴(pose=head_down)\"]）")?;
            let name = args.and_then(|a| a.get("name")).and_then(|x| x.str()).unwrap_or("motif-preview");
            let true_scale = args.and_then(|a| a.get("true_scale")).and_then(|x| x.bool()).unwrap_or(false);
            match crate::library::preview(&labels, &out, name, true_scale) {
                Ok((file, notes)) => Ok(format!("{{\"ok\":true,\"file\":{},\"notes\":[{}]}}", quote(&file),
                    notes.iter().map(|n| quote(n)).collect::<Vec<_>>().join(","))),
                Err(e) => Ok(format!("{{\"ok\":false,\"error\":{}}}", quote(&e))),
            }
        }
        "inkforge_vectorize" => {
            let a = args.ok_or("缺参数：path（参考图 PNG）、name（模板名）")?;
            let path = a.get("path").and_then(|x| x.str()).ok_or("缺 path（参考图 PNG 路径）")?;
            let name = a.get("name").and_then(|x| x.str()).ok_or("缺 name（新模板名）")?;
            let opt = crate::library::trace_options(a.get("colors").and_then(|x| x.num()).map(|n| n as usize),
                if a.get("human").and_then(|x| x.bool()) == Some(true) { Some("human") } else { a.get("class").and_then(|x| x.str()) }, a.get("faces").and_then(|x| x.str()),
                a.get("shadow").and_then(|x| x.bool()))?;
            let save = if a.get("save").and_then(|x| x.bool()) == Some(false) { None } else { c.motif_dir.as_deref() };
            match crate::library::vectorize(path, name, &opt, save) {
                Ok((def, saved)) => Ok(format!("{{\"ok\":true,\"name\":{},\"parts\":{},\"saved\":{},\"define_motif\":{}}}",
                    quote(&def.name), def.parts.len(),
                    saved.map(|p| quote(&p.display().to_string())).unwrap_or_else(|| "null".into()), def.to_json())),
                Err(e) => Ok(format!("{{\"ok\":false,\"error\":{}}}", quote(&e))),
            }
        }
        "inkforge_undo" => Ok(format!("{{\"ok\":{},\"revision\":{}}}", c.doc.undo(), c.doc.revision)),
        "inkforge_export" => {
            let kind = args.and_then(|a| a.get("format")).and_then(|x| x.str()).unwrap_or("scene");
            let text = match kind {
                "svg" => exporters::svg(&c.doc), "dxf" => exporters::dxf(&c.doc),
                "step" => {
                    match first_profile(&c.doc) {
                        Some(p) => to_step(&solid_from_profile(&p, 10.4, "export_part")),
                        None => "# 无可见闭合轮廓，跳过精确实体导出\n".into(),
                    }
                }
                "drawing" => {
                    let p = first_profile(&c.doc).unwrap_or_default();
                    drawing_svg(&c.doc, &p, 10.4, "export_part")
                }
                _ => exporters::scene_json(&c.doc),
            };
            Ok(format!("{{\"format\":{},\"bytes\":{},\"preview\":{}}}",
                       quote(kind), text.len(), quote(&text.chars().take(240).collect::<String>())))
        }
        t => Err(format!("未知工具 {}", t)),
    }
}

fn rejected(e: &str) -> String { format!("{{\"ok\":false,\"rejected\":{}}}", quote(e)) }

fn inkforge_draft(c: &mut Ctx, a: &J, out: &str) -> Result<String, String> {
    let (d, intent) = match draft_arg(a) { Ok(Some(x)) => x, Ok(None) => return Err("缺 ink 或 path 参数".into()), Err(e) => return Ok(rejected(&e)) };
    let st = crate::refine::state(&d, &draft::Opts { intent: intent.clone(), pins: vec![] })?;
    crate::refine::write_draft(&d, out)?;
    let full = if a.get("full").and_then(|x| x.bool()) == Some(true) { format!(",\"draft\":{}", d.to_json()) } else { String::new() };
    let r = format!("{{\"ok\":true,\"groups\":{},\"prims\":{},\"preview\":{},\"state\":{},\"rules\":{}{}}}", d.groups.len(), d.prims.len(),
        quote(&format!("{}/draft-preview.svg", out)), quote(&st), quote(providers::prompts::REFINE_SYSTEM_PROMPT), full);
    c.draft = Some((d, intent));
    Ok(r)
}

const REFINE: &str = "refine";

/// 当前场景是否仍是上次细化的原样
fn untouched_refine(doc: &Document) -> bool {
    let mut live = vec![];
    for a in &doc.audit { if a.action == "undo" { live.pop(); } else { live.push(a); } }
    live.len() == doc.history.len() && live.last().is_some_and(|a| a.action == REFINE && a.actor == REFINE)
}

fn inkforge_refine(c: &mut Ctx, a: &J, out: &str) -> Result<String, String> {
    match draft_arg(a) { Ok(Some(x)) => c.draft = Some(x), Ok(None) => {}, Err(e) => return Ok(rejected(&e)) }
    let (d, prev) = c.draft.clone().ok_or("还没有底稿：先调用 inkforge_draft，或带上 ink / path")?;
    if !c.doc.objects.is_empty() && !untouched_refine(&c.doc) && a.get("replace").and_then(|x| x.bool()) != Some(true) {
        return Ok(rejected("当前场景已有内容；确认用细化结果替换请加 \"replace\":true"));
    }
    let pins = a.get("labels").and_then(|x| x.obj()).unwrap_or(&[]).iter().filter_map(|(k, v)| Some((k.clone(), v.str()?.to_string()))).collect();
    let opts = draft::Opts { intent: a.get("intent").and_then(|x| x.str()).map(String::from).unwrap_or(prev), pins };
    let res = match json_arg(a, "plan") { Some(p) => crate::refine::from_plan(&d, &p, &opts), None => crate::refine::offline(&d, &opts, vec![]) };
    let r = match res { Ok(r) => r, Err(e) => return Ok(rejected(&e)) };
    let check = crate::refine::check_json(&r.out.check);
    if !r.ok { return Ok(format!("{{\"ok\":false,\"check\":{}}}", check)); }
    let png = crate::refine::write(&d, &opts, &r, out)?;
    // 换入是当前文档上的一个原子步：可撤销，revision 接着涨
    let before = c.doc.snapshot();
    c.doc.restore(&r.out.doc.snapshot());
    c.doc.revision = before.revision;
    c.doc.next_id = c.doc.next_id.max(r.out.doc.next_id);
    c.doc.ink.extend(r.out.doc.ink);
    let id = format!("{}-{}", REFINE, c.doc.audit.len());
    c.doc.commit(before, &id, REFINE, REFINE);
    crate::library::save_changed(c.motif_dir.as_deref(), &c.doc.motif_defs, &r.out.doc.motif_defs);
    let notes = r.out.notes.iter().map(|n| quote(n)).collect::<Vec<_>>().join(",");
    let res = format!("{{\"ok\":true,\"revision\":{},\"check\":{},\"notes\":[{}],\"plan\":{},\"png\":{},\"svg\":{},\"dxf\":{},\"report\":{}}}",
        c.doc.revision, check, notes, r.out.plan, quote(&png), quote(&format!("{}/refined.svg", out)), quote(&format!("{}/refined.dxf", out)), quote(&format!("{}/refine-report.txt", out)));
    c.draft = Some((d, opts.intent));
    Ok(res)
}

fn initialize(id: &str) -> String {
    format!("{{\"jsonrpc\":\"2.0\",\"id\":{},\"result\":{{\"protocolVersion\":\"2024-11-05\",\"capabilities\":{{\"tools\":{{}}}},\"serverInfo\":{{\"name\":\"inkforge\",\"version\":\"{}\"}}}}}}",
        id, env!("CARGO_PKG_VERSION"))
}

pub fn run() -> Result<(), String> {
    let mut c = Ctx { doc: Document::new(), ex: Executor { actor: "mcp-agent".into() }, last_downgrade: 0, draft: None, motif_dir: crate::library::save_dir() };
    eprintln!("inkforge MCP stdio 服务已启动（工具：{}）", TOOLS.join(", "));
    let stdin = io::stdin();
    for line in stdin.lock().lines() {
        let line = match line { Ok(l) => l, Err(_) => break };
        if line.trim().is_empty() { continue; }
        let j = match parse(&line) { Ok(v) => v, Err(e) => {
            println!("{}", error("null", -32700, &e)); io::stdout().flush().ok(); continue;
        }};
        let id = j.get("id").map(|x| match x { J::Num(n) => format!("{}", *n as i64), J::Str(s) => quote(s), _ => "null".into() })
            .unwrap_or_else(|| "null".into());
        let method = j.get("method").and_then(|x| x.str()).unwrap_or("");
        let out = match method {
            "initialize" => initialize(&id),
            "tools/list" => result(&id, &tool_desc()),
            "tools/call" => {
                let name = j.get("params").and_then(|p| p.get("name")).and_then(|x| x.str()).unwrap_or("");
                let args = j.get("params").and_then(|p| p.get("arguments"));
                match call(&mut c, name, args) {
                    Ok(text) => result(&id, &text),
                    Err(e) => error(&id, -32602, &e),
                }
            }
            "notifications/initialized" => continue,
            m => error(&id, -32601, &format!("未知方法 {}", m)),
        };
        println!("{}", out);
        io::stdout().flush().ok();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tool_list_is_valid_json() {
        let d = tool_desc();
        assert!(parse(&d).is_ok());
        assert!(d.contains("inkforge_apply"));
        assert!(d.contains("inkforge_deliver"));
    }
    #[test]
    fn initialize_reports_the_cargo_version() {
        let j = parse(&initialize("1")).unwrap();
        let v = j.get("result").and_then(|r| r.get("serverInfo")).and_then(|s| s.get("version")).and_then(|x| x.str()).map(String::from);
        assert_eq!(v.as_deref(), Some(env!("CARGO_PKG_VERSION")));
    }
    #[test]
    fn responses_are_valid_json() {
        assert!(parse(&result("1", "hello")).is_ok());
        assert!(parse(&error("null", -32601, "bad")).is_ok());
    }
    #[test]
    fn inspect_and_labels() {
        let c = Ctx { doc: Document::new(), ex: Executor { actor: "t".into() }, last_downgrade: 0, draft: None, motif_dir: None };
        assert!(parse(&inspect(&c)).is_ok());
        assert!(labels(&c).is_empty());
    }

    #[test]
    fn inspect_lists_persistent_relations() {
        let mut c = Ctx { doc: Document::new(), ex: Executor { actor: "t".into() }, last_downgrade: 0, draft: None, motif_dir: None };
        c.doc.relations.push(ink_core::RelationRecord {
            tag: "on(毛驴,地面)#4@0".into(), json: r#"{"rel":"on","a":"毛驴","b":"地面"}"#.into() });
        let j = parse(&inspect(&c)).unwrap();
        let rels = j.get("relations").and_then(|x| x.arr()).unwrap();
        assert_eq!(rels[0].get("tag").and_then(|x| x.str()), Some("on(毛驴,地面)#4@0"));
        assert_eq!(rels[0].get("rel").and_then(|r| r.get("b")).and_then(|x| x.str()), Some("地面"));
    }

    #[test]
    fn inspect_reports_region_edit_partition() {
        let mut c = Ctx { doc: Document::new(), ex: Executor { actor: "t".into() }, last_downgrade: 0, draft: None, motif_dir: None };
        apply_json_for_test(&mut c, r#"[{"op":"region","action":"add","name":"背景区","bbox":{"min_x":0,"min_y":0,"max_x":50,"max_y":50}},
            {"op":"add_object","shape":"ellipse","center":[10,10],"semi_major":4,"semi_minor":4,"rotation":0},
            {"op":"add_object","shape":"ellipse","center":[100,100],"semi_major":4,"semi_minor":4,"rotation":0}]"#);
        let j = parse(&inspect(&c)).unwrap();
        let part = j.get("region_edit").and_then(|x| x.arr()).expect("inspect 应报告区域内外划分");
        assert!(!part.is_empty());
        let first = &part[0];
        assert_eq!(first.get("name").and_then(|x| x.str()), Some("背景区"));
        assert!(first.get("editable").and_then(|x| x.arr()).is_some_and(|a| !a.is_empty()));
        assert!(first.get("locked").and_then(|x| x.arr()).is_some_and(|a| !a.is_empty()));
    }

    #[test]
    fn draft_then_refine_loads_the_scene() {
        let dir = std::env::temp_dir().join(format!("inkforge-serve-refine-{}", std::process::id()));
        let out = dir.display().to_string();
        let mut c = Ctx { doc: Document::new(), ex: Executor { actor: "t".into() }, last_downgrade: 0, draft: None, motif_dir: None };
        let plan = parse(&format!("{{\"plan\":{}}}", include_str!("../../../examples/draft/plate.plan.json"))).unwrap();
        assert!(inkforge_refine(&mut c, &plan, &out).is_err());
        let args = parse(&format!("{{\"ink\":{}}}", include_str!("../../../examples/draft/plate.ink.json"))).unwrap();
        let r = parse(&inkforge_draft(&mut c, &args, &out).unwrap()).unwrap();
        assert_eq!(r.get("prims").and_then(|x| x.num()), Some(5.0));
        assert!(r.get("state").and_then(|x| x.str()).unwrap().contains("circle"));
        let bad = parse(r#"{"plan":{"items":[{"use":"p42","as":"keep"}]}}"#).unwrap();
        assert!(inkforge_refine(&mut c, &bad, &out).unwrap().contains("p42"));
        let r = parse(&inkforge_refine(&mut c, &plan, &out).unwrap()).unwrap();
        assert_eq!(r.get("ok").and_then(|x| x.bool()), Some(true), "{}", r.dump());
        assert!(c.doc.object_by_name("左孔").is_some() && dir.join("refined.png").exists());
        assert!(parse(&inkforge_refine(&mut c, &plan, &out).unwrap()).is_ok());
        c.doc = Document::new();
        apply_json_for_test(&mut c, r#"[{"op":"add_object","shape":"line","from":[0,0],"to":[9,0]}]"#);
        assert!(inkforge_refine(&mut c, &plan, &out).unwrap().contains("replace"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn refine_is_one_undoable_step_and_spares_later_edits() {
        let dir = std::env::temp_dir().join(format!("inkforge-serve-refine2-{}", std::process::id()));
        let out = dir.display().to_string();
        let mut c = Ctx { doc: Document::new(), ex: Executor { actor: "t".into() }, last_downgrade: 0, draft: None, motif_dir: None };
        let args = parse(&format!("{{\"ink\":{}}}", include_str!("../../../examples/draft/plate.ink.json"))).unwrap();
        let rev = |t: String| parse(&t).unwrap().get("revision").and_then(|x| x.num());
        let r1 = rev(inkforge_refine(&mut c, &args, &out).unwrap()).unwrap();
        let r2 = rev(inkforge_refine(&mut c, &args, &out).unwrap()).unwrap();
        assert!(r2 > r1 && r2 == c.doc.revision as f64);
        apply_json_for_test(&mut c, r#"[{"op":"add_object","shape":"line","from":[0,0],"to":[9,0]}]"#);
        let n = c.doc.objects.len();
        assert!(inkforge_refine(&mut c, &args, &out).unwrap().contains("replace"));
        let force = parse(r#"{"replace":true}"#).unwrap();
        assert!(rev(inkforge_refine(&mut c, &force, &out).unwrap()).is_some());
        assert!(c.doc.undo() && c.doc.objects.len() == n);
        // 撤掉后来的修改，又回到原样的细化结果
        assert!(c.doc.undo() && rev(inkforge_refine(&mut c, &args, &out).unwrap()).is_some());
        while c.doc.undo() {}
        assert!(c.doc.objects.is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    fn apply_json_for_test(c: &mut Ctx, cmds: &str) {
        let batch = format!(r#"{{"request_id":"t{}","revision":{},"commands":{}}}"#, c.doc.revision, c.doc.revision, cmds);
        c.ex.apply(&mut c.doc, &Batch::from_json(&batch).unwrap()).unwrap();
    }

    #[test]
    fn defined_motif_is_saved_to_library_and_listed() {
        let dir = std::env::temp_dir().join(format!("inkforge-serve-lib-{}", std::process::id()));
        let mut c = Ctx { doc: Document::new(), ex: Executor { actor: "t".into() }, last_downgrade: 0, draft: None, motif_dir: Some(dir.clone()) };
        let batch = r##"{"request_id":"m","revision":0,"commands":[{"op":"define_motif","motif":{"name":"服务测试灯笼","match":["灯笼"],"class":"prop",
            "palette":{"primary":"#dc2626"},"parts":[{"ellipse":[0.5,0.5,0.4,0.45],"style":"fill","ink":"primary","line":true,"slot":"body"}]}}]}"##;
        let args = parse(&format!("{{\"batch\":{}}}", quote(batch))).unwrap();
        let r = parse(&call(&mut c, "inkforge_apply", Some(&args)).unwrap()).unwrap();
        assert_eq!(r.get("ok").and_then(|x| x.bool()), Some(true), "{:?}", r);
        let saved = r.get("saved_motifs").and_then(|x| x.arr()).unwrap();
        assert_eq!(saved.len(), 1);
        let text = std::fs::read_to_string(saved[0].str().unwrap()).unwrap();
        assert_eq!(motifs::MotifDef::from_json(&text).unwrap().name, "服务测试灯笼");
        let list = call(&mut c, "inkforge_motifs", None).unwrap();
        assert!(list.contains("\"name\":\"服务测试灯笼\",\"builtin\":false"));
        let one = parse(&format!("{{\"name\":{}}}", quote("服务测试灯笼"))).unwrap();
        assert!(call(&mut c, "inkforge_motifs", Some(&one)).unwrap().contains("\"slot\":\"body\""));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(feature = "skia")]
    #[test]
    fn vectorize_tool_turns_a_png_into_a_usable_motif() {
        let dir = std::env::temp_dir().join(format!("inkforge-vec-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut r = evidence::Raster::new(64, 64);
        for y in 0..64 { for x in 0..64 {
            let (dx, dy) = (x as f64 - 32.0, y as f64 - 36.0);
            if dx * dx / 600.0 + dy * dy / 400.0 < 1.0 { r.set(x, y, [30, 120, 200]); }
        } }
        let png = dir.join("ref.png");
        std::fs::write(&png, render::png::encode_rgb(&r)).unwrap();
        let mut c = Ctx { doc: Document::new(), ex: Executor { actor: "t".into() }, last_downgrade: 0, draft: None, motif_dir: Some(dir.clone()) };
        let args = parse(&format!("{{\"path\":{},\"name\":\"矢量测试石\",\"colors\":2}}", quote(&png.display().to_string()))).unwrap();
        let out = parse(&call(&mut c, "inkforge_vectorize", Some(&args)).unwrap()).unwrap();
        assert_eq!(out.get("ok").and_then(|x| x.bool()), Some(true), "{:?}", out);
        assert!(out.get("saved").and_then(|x| x.str()).is_some_and(|p| std::path::Path::new(p).exists()));
        assert!(!motifs::is_placeholder("矢量测试石"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
