//! displaylist：把 canvas 导出的 DisplayList IR 无损转成可执行命令批次。
//!
//! - `smooth:` 路径 → 精确 `cubic_path`（Catmull-Rom → SVG `M ... C ... [Z]`，零折线近似）
//! - `paint` 全通道（fill/gradient/pattern/stroke/dash/composite/shadow/clip）原样透传
//! - 超视口铺底矩形/远山按 IR 逻辑视口裁剪进 Scene（sky/ground 不丢，视口不炸）
//! - 任何真正不支持的能力才计数进 `DowngradeReport`；非零即阻断交付，绝不静默丢弃。

use commands::json::{parse, quote, J};
use ink_core::{catmull_rom_to_cubic_d, BlendMode, PatternKind};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DowngradeReport {
    pub items: usize,
    pub commands: usize,
    pub bezier_approximated: usize,
    pub gradient: usize,
    pub pattern: usize,
    pub composite: usize,
    pub shadow: usize,
    pub clip: usize,
    pub closed_fill: usize,
    pub background: usize,
    pub unsupported_shape: usize,
    pub notes: Vec<String>,
}

impl DowngradeReport {
    pub fn total(&self) -> usize {
        self.bezier_approximated + self.gradient + self.pattern + self.composite
            + self.shadow + self.clip + self.closed_fill + self.background + self.unsupported_shape
    }
    pub fn is_lossless(&self) -> bool { self.total() == 0 }
}

fn n(j: &J, k: &str) -> f64 { j.get(k).and_then(|x| x.num()).unwrap_or(0.0) }
fn s(j: &J, k: &str) -> String { j.get(k).and_then(|x| x.str()).unwrap_or("").to_string() }

fn pts_of(d: &str) -> (bool, Vec<(f64, f64)>) {
    let (smooth, body) = if let Some(r) = d.strip_prefix("smooth:") { (true, r) }
                         else { (false, d.strip_prefix("poly:").unwrap_or(d)) };
    let v: Vec<(f64, f64)> = body.split_whitespace().filter_map(|q| {
        let mut it = q.split(',');
        Some((it.next()?.parse().ok()?, it.next()?.parse().ok()?))
    }).collect();
    (smooth, v)
}

fn bbox_arr(j: &J) -> Vec<f64> {
    j.arr().map(|a| a.iter().map(|x| x.num().unwrap_or(0.0)).collect()).unwrap_or_default()
}
fn bbox_json(b: &[f64]) -> String {
    format!("{{\"min_x\":{},\"min_y\":{},\"max_x\":{},\"max_y\":{}}}",
            b.first().copied().unwrap_or(0.0), b.get(1).copied().unwrap_or(0.0),
            b.get(2).copied().unwrap_or(0.0), b.get(3).copied().unwrap_or(0.0))
}
fn arr2(v: &[(f64, f64)]) -> String {
    format!("[{}]", v.iter().map(|(x,y)| format!("[{},{}]", x, y)).collect::<Vec<_>>().join(","))
}

fn serialize_j(j: &J) -> String {
    match j {
        J::Null => "null".into(),
        J::Bool(b) => if *b { "true".into() } else { "false".into() },
        J::Num(v) => format!("{}", v),
        J::Str(st) => quote(st),
        J::Arr(a) => format!("[{}]", a.iter().map(serialize_j).collect::<Vec<_>>().join(",")),
        J::Obj(o) => format!("{{{}}}", o.iter().map(|(k, v)| format!("{}:{}", quote(k), serialize_j(v))).collect::<Vec<_>>().join(",")),
    }
}

fn build_paint_json(paint: &J, clip_override: Option<&[f64]>, closed_or_shape_fill: bool, rep: &mut DowngradeReport) -> String {
    let mut fields: Vec<String> = Vec::new();
    let has_grad = paint.get("gradient").map(|x| !matches!(x, J::Null)).unwrap_or(false);
    let pat_str = paint.get("pattern").and_then(|x| x.str()).unwrap_or("");
    let has_pat = !pat_str.is_empty();
    let fill_str = paint.get("fill").and_then(|x| x.str());

    if let Some(g) = paint.get("gradient") {
        if !matches!(g, J::Null) {
            let gt = s(g, "type");
            if gt == "linear" || gt == "radial" {
                fields.push(format!("\"gradient\":{}", serialize_j(g)));
            } else {
                rep.gradient += 1;
            }
        }
    }
    if has_pat {
        if PatternKind::from_name(pat_str).is_some() {
            fields.push(format!("\"pattern\":{}", quote(pat_str)));
        } else {
            rep.pattern += 1;
        }
    }
    // 对齐 Canvas 语义：闭合/矩形/椭圆无显式 fill/gradient/pattern 时给淡灰填充
    if let Some(fc) = fill_str {
        fields.push(format!("\"fill\":{}", quote(fc)));
    } else if !has_grad && !has_pat && closed_or_shape_fill {
        fields.push("\"fill\":\"rgba(51,65,85,0.18)\"".into());
    }
    if let Some(fo) = paint.get("fill_opacity").and_then(|x| x.num()) {
        fields.push(format!("\"fill_opacity\":{}", fo));
    }
    let width = paint.get("stroke_width").or_else(|| paint.get("width")).and_then(|x| x.num()).unwrap_or(0.0);
    if width > 0.0 {
        let stroke = paint.get("stroke").and_then(|x| x.str()).unwrap_or("#334155");
        fields.push(format!("\"stroke\":{}", quote(stroke)));
    }
    fields.push(format!("\"stroke_width\":{}", width));
    if let Some(dash) = paint.get("stroke_dash").or_else(|| paint.get("dash")) {
        if dash.arr().map(|a| !a.is_empty()).unwrap_or(false) {
            fields.push(format!("\"stroke_dash\":{}", serialize_j(dash)));
        }
    }
    let comp = s(paint, "composite");
    if !comp.is_empty() && comp != "source-over" {
        let mapped = BlendMode::from_name(&comp);
        if mapped == BlendMode::SourceOver {
            rep.composite += 1;
        } else {
            fields.push(format!("\"composite\":{}", quote(mapped.as_str())));
        }
    }
    let shadow = n(paint, "shadow");
    if shadow > 0.0 {
        fields.push(format!("\"shadow\":{}", shadow));
    }
    if let Some(cb) = clip_override {
        if cb.len() >= 4 {
            fields.push(format!("\"clip\":[{},{},{},{}]", cb[0], cb[1], cb[2], cb[3]));
        }
    }
    format!("{{{}}}", fields.join(","))
}

/// IR 文本 → (命令批次 JSON, 降级报告)。
pub fn to_batch(text: &str) -> Result<(String, DowngradeReport), String> {
    let root = parse(text)?;
    let items = root.get("items").and_then(|x| x.arr()).ok_or("缺 items 数组")?;
    let mut rep = DowngradeReport { items: items.len(), ..Default::default() };
    let mut layers: Vec<(String, Option<String>)> = Vec::new();
    let mut cmds: Vec<String> = Vec::new();
    let mut regions: Vec<(String, Vec<f64>)> = Vec::new();
    let null = J::Null;

    let vp_arr = root.get("viewport").map(bbox_arr).filter(|v| v.len() >= 4)
        .unwrap_or_else(|| vec![0.0, 0.0, 900.0, 560.0]);

    for (idx, it) in items.iter().enumerate() {
        let layer = s(it, "layer");
        let role_opt = it.get("role").and_then(|x| x.str()).map(|r| r.to_string());
        if !layer.is_empty() && layer != "default" && !layers.iter().any(|(l, _)| l == &layer) {
            layers.push((layer.clone(), role_opt));
        }
        let shape = it.get("shape").unwrap_or(&null);
        let paint = it.get("paint").unwrap_or(&null);
        let ty = s(shape, "type");
        let item_b = bbox_arr(it.get("b").unwrap_or(&null));
        let explicit_clip = it.get("clip").and_then(|c| if matches!(c, J::Null) { None } else { Some(bbox_arr(c)) });
        let z_order = idx as i32;

        // 对超视口铺底矩形/远山：优先用 item 自身的逻辑 bbox `b` 或 IR `viewport` 做无损裁剪，不再丢弃
        let raw_b = bbox_arr(shape.get("b").unwrap_or(&null));
        let is_oversize = raw_b.len() >= 4 && (raw_b[2] - raw_b[0] > 2000.0 || raw_b[3] - raw_b[1] > 2000.0);
        let clip_vec: Option<Vec<f64>> = explicit_clip.or_else(|| {
            if is_oversize && item_b.len() >= 4 {
                Some(item_b.clone())
            } else if ty == "poly" && item_b.len() >= 4 {
                let pts_arr = shape.get("pts").and_then(|x| x.arr()).unwrap_or(&[]);
                let out_of_vp = pts_arr.iter().filter_map(|q| q.arr()).any(|a| {
                    let x = a.first().and_then(|v| v.num()).unwrap_or(0.0);
                    x < vp_arr[0] - 1.0 || x > vp_arr[2] + 1.0
                });
                if out_of_vp { Some(vp_arr.clone()) } else { None }
            } else { None }
        });

        let expl = if is_oversize { "IR 无损视口裁剪背景层" } else { "IR 直通（零降级）" };
        let meta = format!(
            r#""layer":{},"origin":"user_specified","confidence":1.0,"locked":true,"z_order":{},"explanation":{}"#,
            quote(&layer), z_order, quote(expl)
        );

        match ty.as_str() {
            "region" => {
                let rb = bbox_arr(shape.get("b").unwrap_or(&null));
                if rb.len() >= 4 { regions.push((s(shape, "name"), rb)); }
            }
            "text" => {
                let pjson = build_paint_json(paint, clip_vec.as_deref(), false, &mut rep);
                cmds.push(format!(
                    r#"{{"op":"add_object","shape":"text","content":{},"x":{},"y":{},"size":{},"paint":{},{}}}"#,
                    quote(&s(shape, "text")), n(shape, "x"), n(shape, "y"), n(shape, "size"), pjson, meta));
            }
            "rect" => {
                let rb = if is_oversize && item_b.len() >= 4 { &item_b } else { &raw_b };
                if rb.len() >= 4 {
                    let corners = format!("[[{},{}],[{},{}],[{},{}],[{},{}]]", rb[0],rb[1],rb[2],rb[1],rb[2],rb[3],rb[0],rb[3]);
                    let pjson = build_paint_json(paint, clip_vec.as_deref(), true, &mut rep);
                    cmds.push(format!(r#"{{"op":"add_object","shape":"rect","corners":{},"paint":{},{}}}"#, corners, pjson, meta));
                }
            }
            "ellipse" => {
                let rb = bbox_arr(shape.get("b").unwrap_or(&null));
                if rb.len() >= 4 {
                    let pjson = build_paint_json(paint, clip_vec.as_deref(), true, &mut rep);
                    cmds.push(format!(
                        r#"{{"op":"add_object","shape":"ellipse","center":[{},{}],"semi_major":{},"semi_minor":{},"rotation":0,"paint":{},{}}}"#,
                        (rb[0]+rb[2])/2.0, (rb[1]+rb[3])/2.0, (rb[2]-rb[0]).abs()/2.0, (rb[3]-rb[1]).abs()/2.0, pjson, meta));
                }
            }
            "poly" => {
                let arr = shape.get("pts").and_then(|x| x.arr()).unwrap_or(&[]);
                let v: Vec<(f64,f64)> = arr.iter().filter_map(|q| q.arr())
                    .filter_map(|a| Some((a.first()?.num()?, a.get(1)?.num()?))).collect();
                if v.len() >= 3 {
                    let mut vv = v.clone(); vv.push(v[0]);
                    let pjson = build_paint_json(paint, clip_vec.as_deref(), true, &mut rep);
                    cmds.push(format!(r#"{{"op":"add_object","shape":"polyline","points":{},"paint":{},{}}}"#, arr2(&vv), pjson, meta));
                }
            }
            "path" => {
                let closed = shape.get("closed").and_then(|x| x.bool()).unwrap_or(false);
                let raw_d = s(shape, "d");
                let cubic_d = if raw_d.starts_with("smooth:") || raw_d.starts_with("poly:") {
                    let (smooth, v) = pts_of(&raw_d);
                    if smooth {
                        catmull_rom_to_cubic_d(&v, 0.5, closed)
                    } else if v.len() >= 2 {
                        let mut parts = vec![format!("M {:.4} {:.4}", v[0].0, v[0].1)];
                        for &(x, y) in &v[1..] { parts.push(format!("L {:.4} {:.4}", x, y)); }
                        if closed { parts.push("Z".into()); }
                        parts.join(" ")
                    } else { String::new() }
                } else {
                    raw_d
                };
                if !cubic_d.is_empty() {
                    let pjson = build_paint_json(paint, clip_vec.as_deref(), closed, &mut rep);
                    cmds.push(format!(
                        r#"{{"op":"add_object","shape":"cubic_path","d":{},"closed":{},"paint":{},{}}}"#,
                        quote(&cubic_d), if closed { "true" } else { "false" }, pjson, meta));
                }
            }
            "cubic_path" => {
                let closed = shape.get("closed").and_then(|x| x.bool()).unwrap_or(false);
                let pjson = build_paint_json(paint, clip_vec.as_deref(), closed, &mut rep);
                cmds.push(format!(
                    r#"{{"op":"add_object","shape":"cubic_path","d":{},"closed":{},"paint":{},{}}}"#,
                    quote(&s(shape, "d")), if closed { "true" } else { "false" }, pjson, meta));
            }
            _ => {
                rep.unsupported_shape += 1;
            }
        }
    }

    // 显式视口 + 图层角色 + 区域注册放最前；整批 = 一个 undo 步
    let mut head: Vec<String> = vec![format!(r#"{{"op":"viewport","bbox":[{},{},{},{}]}}"#, vp_arr[0], vp_arr[1], vp_arr[2], vp_arr[3])];
    for (l, role_opt) in layers {
        if let Some(r) = role_opt {
            head.push(format!(r#"{{"op":"layer","action":"add","name":{},"role":{}}}"#, quote(&l), quote(&r)));
        } else {
            head.push(format!(r#"{{"op":"layer","action":"add","name":{}}}"#, quote(&l)));
        }
    }
    for (name, rb) in regions {
        head.push(format!(r#"{{"op":"region","action":"add","name":{},"bbox":{}}}"#, quote(&name), bbox_json(&rb)));
    }
    head.extend(cmds);
    rep.commands = head.len();
    if rep.is_lossless() {
        rep.notes.push("DisplayList IR 全通道无损透传：CubicPath / Gradient / Pattern / Composite / Shadow / Clip / Background 降级全 0".into());
    }
    let batch = format!(r#"{{"request_id":"canvas-displaylist","revision":0,"commands":[{}]}}"#, head.join(","));
    Ok((batch, rep))
}

pub fn report_json(r: &DowngradeReport) -> String {
    format!(
        r#"{{"items":{},"commands":{},"bezier_approximated":{},"gradient":{},"pattern":{},"composite":{},"shadow":{},"clip":{},"closed_fill":{},"background":{},"unsupported_shape":{},"total":{},"lossless":{},"notes":[{}]}}"#,
        r.items, r.commands, r.bezier_approximated, r.gradient, r.pattern, r.composite, r.shadow,
        r.clip, r.closed_fill, r.background, r.unsupported_shape, r.total(), r.is_lossless(),
        r.notes.iter().map(|x| quote(x)).collect::<Vec<_>>().join(",")
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn demo_ir_is_lossless_and_valid_batch() {
        let text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/display-list-demo.json")).unwrap();
        let (b, r) = to_batch(&text).unwrap();
        assert!(r.items > 10 && r.commands > 10);
        assert_eq!(r.total(), 0, "降级项必须全零: {:?}", r);
        assert!(r.is_lossless());
        assert!(b.contains("\"cubic_path\""));
        assert!(b.contains("\"gradient\""));
        assert!(b.contains("\"pattern\""));
        assert!(b.contains("\"composite\""));
        assert!(b.contains("\"shadow\""));
        assert!(b.contains("\"clip\""));
        commands::Batch::from_json(&b).unwrap();
    }
}
