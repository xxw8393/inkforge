//! motifs：语义图元的参数化矢量绘制模板。
//!
//! 之前 `SemanticInstance` 只是一个带 label 的虚线包围盒（占位符），
//! 导致"画出了链路、没画出内容"。本层把 label 映射成真实可绘制的图元集合，
//! 坐标归一化到 0..1 后按包围盒缩放；不依赖任何模型，纯确定性几何。
//!
//! 关键：exporters / evidence / render(skia) 三处共用同一份 motif，
//! 才能保证"导出的 SVG = 内核光栅视图 = 所见即所得效果图"。

#[derive(Clone, Debug, PartialEq)]
pub struct Frame { pub x0: f64, pub y0: f64, pub x1: f64, pub y1: f64 }

impl Frame {
    pub fn w(&self) -> f64 { (self.x1 - self.x0).max(1e-6) }
    pub fn h(&self) -> f64 { (self.y1 - self.y0).max(1e-6) }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    Line([f64; 2], [f64; 2]),
    Poly(Vec<[f64; 2]>),           // 开放折线
    Polygon(Vec<[f64; 2]>),        // 闭合多边形
    Ellipse { cx: f64, cy: f64, rx: f64, ry: f64, rot: f64 },
    Cubic { d: String, closed: bool }, // 三次贝塞尔一等公民
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Style { Outline, SoftFill, Dashed }

#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub shape: Shape,
    pub style: Style,
    pub slot: Option<&'static str>,
}

fn l(a: [f64;2], b: [f64;2]) -> Part { Part { shape: Shape::Line(a,b), style: Style::Outline, slot: None } }
fn p(v: Vec<[f64;2]>) -> Part { Part { shape: Shape::Poly(v), style: Style::Outline, slot: None } }
fn g(v: Vec<[f64;2]>, s: Style) -> Part { Part { shape: Shape::Polygon(v), style: s, slot: None } }
fn e(cx: f64, cy: f64, rx: f64, ry: f64) -> Part {
    Part { shape: Shape::Ellipse { cx, cy, rx, ry, rot: 0.0 }, style: Style::Outline, slot: None }
}
fn fill_e(cx: f64, cy: f64, rx: f64, ry: f64) -> Part {
    Part { shape: Shape::Ellipse { cx, cy, rx, ry, rot: 0.0 }, style: Style::SoftFill, slot: None }
}
fn with_slot(mut part: Part, name: &'static str) -> Part { part.slot = Some(name); part }

fn scale_cubic(d: &str, ox: f64, oy: f64, sx: f64, sy: f64) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut toks = d.split_whitespace().peekable();
    while let Some(t) = toks.next() {
        match t {
            "M" | "L" => {
                if let (Some(xs), Some(ys)) = (toks.next(), toks.next()) {
                    let x: f64 = xs.parse().unwrap_or(0.0);
                    let y: f64 = ys.parse().unwrap_or(0.0);
                    out.push(format!("{} {:.4} {:.4}", t, ox + x * sx, oy + y * sy));
                }
            }
            "C" => {
                let mut ns = [0.0f64; 6];
                for k in 0..6 { ns[k] = toks.next().and_then(|v| v.parse().ok()).unwrap_or(0.0); }
                out.push(format!("C {:.4} {:.4} {:.4} {:.4} {:.4} {:.4}",
                    ox + ns[0]*sx, oy + ns[1]*sy,
                    ox + ns[2]*sx, oy + ns[3]*sy,
                    ox + ns[4]*sx, oy + ns[5]*sy));
            }
            "Z" => out.push("Z".into()),
            _ => {}
        }
    }
    out.join(" ")
}

/// 归一化坐标 → 实际坐标。
/// `contain=true` 时等比缩放 + 水平居中 + 贴底（AnchorBottom），杜绝人物/动物被拉成细长椭圆；
/// `false` 时按包围盒拉伸，用于船壳、山洞、球冠这类本就要贴合锚框的几何模板。
fn scale(parts: Vec<Part>, f: &Frame, contain: bool) -> Vec<Part> {
    let (sx, sy) = (f.w(), f.h());
    let s = if contain { sx.min(sy) } else { 1.0 };
    let (ox, oy) = if contain { (f.x0 + (sx - s) / 2.0, f.y0 + (sy - s)) }
                   else { (f.x0, f.y0) };
    let (fx, fy) = if contain { (s, s) } else { (sx, sy) };
    let m = |q: [f64;2]| -> [f64;2] { [ox + q[0] * fx, oy + q[1] * fy] };
    parts.into_iter().map(|mut part| {
        part.shape = match part.shape {
            Shape::Line(a,b) => Shape::Line(m(a), m(b)),
            Shape::Poly(v) => Shape::Poly(v.into_iter().map(m).collect()),
            Shape::Polygon(v) => Shape::Polygon(v.into_iter().map(m).collect()),
            Shape::Ellipse { cx, cy, rx, ry, rot } => {
                let c = m([cx, cy]);
                Shape::Ellipse { cx: c[0], cy: c[1], rx: rx * fx, ry: ry * fy, rot }
            }
            Shape::Cubic { d, closed } => Shape::Cubic { d: scale_cubic(&d, ox, oy, fx, fy), closed },
        };
        part
    }).collect()
}

fn humanoid() -> Vec<Part> {
    vec![
        fill_e(0.5, 0.16, 0.15, 0.14),                       // 头
        g(vec![[0.34,0.33],[0.66,0.33],[0.72,0.72],[0.28,0.72]], Style::SoftFill), // 袍身
        p(vec![[0.34,0.38],[0.14,0.60],[0.10,0.78]]),      // 左臂
        p(vec![[0.66,0.38],[0.86,0.60],[0.90,0.78]]),      // 右臂
        l([0.40,0.72],[0.36,0.96]), l([0.60,0.72],[0.64,0.96]),
        l([0.30,0.96],[0.42,0.96]), l([0.58,0.96],[0.70,0.96]),
    ]
}
fn tree() -> Vec<Part> {
    vec![
        g(vec![[0.5,0.02],[0.12,0.60],[0.88,0.60]], Style::SoftFill),
        g(vec![[0.5,0.24],[0.18,0.78],[0.82,0.78]], Style::SoftFill),
        l([0.5,0.60],[0.5,0.98]),
        l([0.42,0.98],[0.58,0.98]),
    ]
}
/// 侧视毛驴：躯干/长脸/长耳/鬃毛/四腿与蹄/尾/眼/驮鞍，归一化 0..1。
/// 暴露 `mane` / `tail` / `saddle` 槽位，细化时直接替换槽位而不叠加新折线。
fn donkey() -> Vec<Part> {
    vec![
        // 躯干（三次贝塞尔平滑背腹轮廓）
        with_slot(Part {
            shape: Shape::Cubic {
                d: "M 0.17 0.48 C 0.17 0.37 0.28 0.34 0.45 0.34 C 0.61 0.34 0.72 0.37 0.76 0.44 C 0.78 0.56 0.74 0.67 0.64 0.70 C 0.50 0.72 0.32 0.71 0.22 0.65 C 0.16 0.61 0.16 0.54 0.17 0.48 Z".into(),
                closed: true,
            },
            style: Style::SoftFill,
            slot: None,
        }, "body"),
        // 脖子（平滑接入肩部与头后）
        Part {
            shape: Shape::Cubic {
                d: "M 0.69 0.39 C 0.74 0.34 0.80 0.25 0.85 0.20 L 0.90 0.25 C 0.86 0.33 0.81 0.41 0.76 0.46 Z".into(),
                closed: true,
            },
            style: Style::SoftFill,
            slot: None,
        },
        // 两只长耳（从头顶外缘长出，不穿进头轮廓）
        Part {
            shape: Shape::Cubic {
                d: "M 0.84 0.18 C 0.81 0.10 0.81 0.03 0.84 0.01 C 0.86 0.01 0.88 0.08 0.89 0.17 Z".into(),
                closed: true,
            },
            style: Style::SoftFill,
            slot: None,
        },
        Part {
            shape: Shape::Cubic {
                d: "M 0.90 0.17 C 0.92 0.08 0.95 0.01 0.98 0.02 C 0.99 0.06 0.97 0.13 0.94 0.19 Z".into(),
                closed: true,
            },
            style: Style::SoftFill,
            slot: None,
        },
        // 长脸与口鼻（放在耳后连接之后，轮廓整洁）
        Part {
            shape: Shape::Cubic {
                d: "M 0.83 0.19 C 0.87 0.16 0.94 0.17 0.98 0.23 C 1.00 0.27 0.99 0.33 0.94 0.35 C 0.89 0.36 0.84 0.33 0.83 0.26 Z".into(),
                closed: true,
            },
            style: Style::SoftFill,
            slot: None,
        },
        // 鬃毛（短锯齿沿颈背）
        with_slot(p(vec![[0.71,0.36],[0.70,0.31],[0.75,0.32],[0.74,0.27],[0.79,0.28],[0.79,0.23],[0.83,0.21]]), "mane"),
        // 四腿 + 蹄
        p(vec![[0.26,0.66],[0.24,0.84],[0.23,0.96]]),
        p(vec![[0.40,0.70],[0.41,0.86],[0.42,0.96]]),
        p(vec![[0.64,0.68],[0.67,0.84],[0.69,0.96]]),
        p(vec![[0.73,0.63],[0.76,0.82],[0.79,0.96]]),
        l([0.19,0.96],[0.27,0.96]), l([0.38,0.96],[0.46,0.96]),
        l([0.65,0.96],[0.73,0.96]), l([0.75,0.96],[0.83,0.96]),
        // 尾巴与尾穗
        with_slot(Part {
            shape: Shape::Cubic {
                d: "M 0.17 0.48 C 0.10 0.52 0.07 0.62 0.09 0.74".into(),
                closed: false,
            },
            style: Style::Outline,
            slot: None,
        }, "tail"),
        p(vec![[0.09,0.74],[0.05,0.81],[0.10,0.80],[0.12,0.86]]),
        // 眼、鼻孔、嘴线
        fill_e(0.905,0.235,0.015,0.014),
        e(0.962,0.285,0.010,0.008),
        l([0.925,0.320],[0.970,0.320]),
        // 驮鞍与肚带
        with_slot(g(vec![[0.40,0.34],[0.60,0.34],[0.63,0.44],[0.38,0.44]], Style::SoftFill), "saddle"),
        l([0.50,0.44],[0.50,0.71]),
    ]
}
fn mountain() -> Vec<Part> {
    vec![
        g(vec![[0.5,0.04],[0.02,0.94],[0.98,0.94]], Style::SoftFill),
        p(vec![[0.32,0.36],[0.42,0.24],[0.50,0.34],[0.58,0.22],[0.68,0.36]]), // 雪线
    ]
}

/// 语义实例是否为等比 Contain 缩放（供 Hard Gates 畸变检测与渲染共用）。
pub fn is_contain_label(label: &str) -> bool {
    let has = |k: &str| label.contains(k);
    has("毛驴") || has("驴") || has("donkey") || has("骡")
        || has("兔子") || has("兔") || has("乌龟") || has("龟")
        || has("救生圈") || has("圆环") || has("人") || has("阿里巴巴")
        || has("主角") || has("大盗") || has("油罐") || has("坛")
        || has("树") || has("森林")
}

/// label → 参数化绘制模板。关键词命中，未命中时退回虚线包围框（占位语义仍可见）。
pub fn motif(label: &str, f: &Frame) -> Vec<Part> {
    let s = label.to_string();
    let has = |k: &str| s.contains(k);
    let mut v: Vec<Part> = if has("船体") || has("船壳") || has("舷弧") || has("救生艇") || has("船") {
        // 专业侧视救生艇船体：三次贝塞尔舷弧/龙骨/尾柱/水线/横肋/坐板
        vec![
            with_slot(Part {
                shape: Shape::Cubic {
                    d: "M 0.04 0.30 C 0.24 0.39 0.72 0.38 0.96 0.20 C 0.94 0.56 0.87 0.77 0.74 0.84 C 0.56 0.89 0.30 0.88 0.14 0.82 C 0.07 0.74 0.05 0.54 0.04 0.30 Z".into(),
                    closed: true,
                },
                style: Style::SoftFill,
                slot: None,
            }, "hull_body"),
            with_slot(Part {
                shape: Shape::Cubic {
                    d: "M 0.04 0.30 C 0.24 0.39 0.72 0.38 0.96 0.20".into(),
                    closed: false,
                },
                style: Style::Outline,
                slot: None,
            }, "sheer_curve"),
            // 护舷带（与舷弧平行下移）
            Part {
                shape: Shape::Cubic {
                    d: "M 0.045 0.37 C 0.25 0.46 0.72 0.45 0.95 0.28".into(),
                    closed: false,
                },
                style: Style::Outline,
                slot: None,
            },
            // 甲板/坐板线
            l([0.14, 0.45], [0.86, 0.45]),
            // 设计水线（虚线）
            with_slot(Part {
                shape: Shape::Line([0.00, 0.64], [1.00, 0.64]),
                style: Style::Dashed,
                slot: None,
            }, "waterline"),
            // 龙骨线
            Part {
                shape: Shape::Cubic {
                    d: "M 0.14 0.82 C 0.32 0.90 0.58 0.91 0.76 0.84".into(),
                    closed: false,
                },
                style: Style::Outline,
                slot: None,
            },
            // 内部横肋板 F1..F3
            with_slot(l([0.30, 0.42], [0.30, 0.85]), "rib_1"),
            with_slot(l([0.50, 0.43], [0.50, 0.87]), "rib_2"),
            with_slot(l([0.70, 0.40], [0.70, 0.84]), "rib_3"),
        ]
    } else if has("救生圈") || has("圆环") {
        // 标准救生圈：内外环 + 45° 四段色带切线 + 中心十字点划线
        let mut v = vec![
            e(0.5, 0.5, 0.45, 0.45),
            e(0.5, 0.5, 0.24, 0.24),
        ];
        for i in 0..8 {
            let a = i as f64 * std::f64::consts::TAU / 8.0 + std::f64::consts::FRAC_PI_8;
            let (c, si) = (a.cos(), a.sin());
            v.push(l([0.5 + 0.24 * c, 0.5 + 0.24 * si], [0.5 + 0.45 * c, 0.5 + 0.45 * si]));
        }
        v.push(Part { shape: Shape::Line([0.00, 0.50], [1.00, 0.50]), style: Style::Dashed, slot: None });
        v.push(Part { shape: Shape::Line([0.50, 0.00], [0.50, 1.00]), style: Style::Dashed, slot: None });
        v
    } else if has("兔子") || has("兔") {
        vec![
            fill_e(0.46,0.62,0.34,0.26), fill_e(0.72,0.42,0.19,0.18),
            p(vec![[0.68,0.28],[0.62,0.04],[0.74,0.22]]),
            p(vec![[0.78,0.28],[0.84,0.04],[0.88,0.26]]),
            e(0.12,0.62,0.10,0.10),
            l([0.32,0.84],[0.28,0.96]), l([0.60,0.84],[0.64,0.96]),
            e(0.76,0.40,0.025,0.025),
        ]
    } else if has("乌龟") || has("龟") {
        vec![
            g(vec![[0.22,0.62],[0.30,0.32],[0.70,0.32],[0.78,0.62]], Style::SoftFill),
            p(vec![[0.22,0.62],[0.78,0.62]]),
            l([0.36,0.38],[0.36,0.62]), l([0.64,0.38],[0.64,0.62]),
            l([0.50,0.32],[0.50,0.62]),
            fill_e(0.88,0.52,0.12,0.11),
            l([0.28,0.62],[0.20,0.86]), l([0.70,0.62],[0.80,0.86]),
        ]
    } else if has("山洞") || has("芝麻") || has("洞口") || has("拱门") {
        vec![
            g(vec![[0.06,0.98],[0.06,0.44],[0.50,0.04],[0.94,0.44],[0.94,0.98]], Style::SoftFill),
            g(vec![[0.22,0.98],[0.22,0.50],[0.50,0.22],[0.78,0.50],[0.78,0.98]], Style::Dashed),
            l([0.06,0.98],[0.94,0.98]),
        ]
    } else if has("油罐") || has("大盗") || has("坛") {
        // 等比缩放右侧人物（0.40 × 0.40 贴底），避免被压成细长面条
        let mut v = vec![
            g(vec![[0.08,0.42],[0.16,0.96],[0.54,0.96],[0.62,0.42]], Style::SoftFill),
            e(0.35,0.42,0.27,0.09),
            l([0.10,0.58],[0.60,0.58]),
        ];
        let (hs, hx, hy) = (0.48, 0.56, 0.48);
        v.extend(humanoid().into_iter().map(|mut q| {
            q.shape = match q.shape {
                Shape::Line(a,b) => Shape::Line([hx+a[0]*hs, hy+a[1]*hs], [hx+b[0]*hs, hy+b[1]*hs]),
                Shape::Poly(w) => Shape::Poly(w.into_iter().map(|z|[hx+z[0]*hs, hy+z[1]*hs]).collect()),
                Shape::Polygon(w) => Shape::Polygon(w.into_iter().map(|z|[hx+z[0]*hs, hy+z[1]*hs]).collect()),
                Shape::Ellipse{cx,cy,rx,ry,rot} => Shape::Ellipse{cx:hx+cx*hs, cy:hy+cy*hs, rx:rx*hs, ry:ry*hs, rot},
                Shape::Cubic{d,closed} => Shape::Cubic{d: scale_cubic(&d, hx, hy, hs, hs), closed},
            }; q
        }));
        v
    } else if has("毛驴") || has("驴") || has("donkey") || has("骡") {
        donkey()
    } else if has("树") || has("森林") {
        tree()
    } else if has("山") || has("峰") {
        mountain()
    } else if has("球冠") || has("球面") || has("球体") {
        // 教科书级球冠示意：球冠弧 + 实线前底弧 + 虚线后底弧 + 球心 O 虚线半径 R + 直角标记 + 冠高 h 箭头 + θ 圆弧
        vec![
            // 球冠表面轮廓（三次贝塞尔半圆弧近似）
            with_slot(Part {
                shape: Shape::Cubic {
                    d: "M 0.12 0.54 C 0.12 0.25 0.30 0.08 0.50 0.08 C 0.70 0.08 0.88 0.25 0.88 0.54".into(),
                    closed: false,
                },
                style: Style::Outline,
                slot: None,
            }, "cap_arc"),
            // 下方完整母球参考虚线弧
            Part {
                shape: Shape::Cubic {
                    d: "M 0.12 0.54 C 0.12 0.78 0.30 0.94 0.50 0.94 C 0.70 0.94 0.88 0.78 0.88 0.54".into(),
                    closed: false,
                },
                style: Style::Dashed,
                slot: None,
            },
            // 底面截面椭圆前半实线
            with_slot(Part {
                shape: Shape::Cubic {
                    d: "M 0.12 0.54 C 0.12 0.61 0.29 0.64 0.50 0.64 C 0.71 0.64 0.88 0.61 0.88 0.54".into(),
                    closed: false,
                },
                style: Style::Outline,
                slot: None,
            }, "base_rim"),
            // 底面截面椭圆后半虚线（正确前后遮挡！）
            Part {
                shape: Shape::Cubic {
                    d: "M 0.12 0.54 C 0.12 0.47 0.29 0.44 0.50 0.44 C 0.71 0.44 0.88 0.47 0.88 0.54".into(),
                    closed: false,
                },
                style: Style::Dashed,
                slot: None,
            },
            // 球心 O 中心竖轴（虚线延伸至底圆心）
            Part { shape: Shape::Line([0.50, 0.54], [0.50, 0.96]), style: Style::Dashed, slot: None },
            fill_e(0.50, 0.74, 0.015, 0.015), // 球心 O
            // 冠高 h（实线 + 顶部小三角箭头）
            with_slot(l([0.50, 0.54], [0.50, 0.09]), "height_line"),
            g(vec![[0.50, 0.08], [0.475, 0.13], [0.525, 0.13]], Style::SoftFill),
            // 截面半径 r
            with_slot(l([0.50, 0.54], [0.88, 0.54]), "radius_line"),
            // 直角符号 ∟
            p(vec![[0.50, 0.50], [0.54, 0.50], [0.54, 0.54]]),
            // 球半径 R 斜线（从球心 O 到截面右边缘）
            Part { shape: Shape::Line([0.50, 0.74], [0.88, 0.54]), style: Style::Dashed, slot: None },
            // 夹角 θ 圆弧
            Part {
                shape: Shape::Cubic {
                    d: "M 0.50 0.62 C 0.54 0.62 0.57 0.65 0.585 0.695".into(),
                    closed: false,
                },
                style: Style::Outline,
                slot: None,
            },
        ]
    } else if has("人") || has("阿里巴巴") || has("主角") {
        humanoid()
    } else if has("板书") || has("框") || has("标题") {
        vec![g(vec![[0.0,0.0],[1.0,0.0],[1.0,1.0],[0.0,1.0]], Style::Dashed)]
    } else {
        // 未命中：保留虚线包围框，语义实例身份仍可见
        vec![g(vec![[0.0,0.0],[1.0,0.0],[1.0,1.0],[0.0,1.0]], Style::Dashed)]
    };
    if v.len() == 1 && matches!(&v[0].shape, Shape::Polygon(_)) && (has("树林") || has("群山")) {
        v.push(l([0.10,0.96],[0.90,0.96]));
    }
    scale(v, f, is_contain_label(&s))
}

fn flatten_cubic_str(d: &str, segs: usize) -> Vec<((f64, f64), (f64, f64))> {
    let mut out = Vec::new();
    let mut toks = d.split_whitespace().peekable();
    let mut cur = (0.0f64, 0.0f64);
    let mut start = (0.0f64, 0.0f64);
    while let Some(t) = toks.next() {
        match t {
            "M" => {
                let x: f64 = toks.next().and_then(|v| v.parse().ok()).unwrap_or(0.0);
                let y: f64 = toks.next().and_then(|v| v.parse().ok()).unwrap_or(0.0);
                cur = (x, y); start = (x, y);
            }
            "L" => {
                let x: f64 = toks.next().and_then(|v| v.parse().ok()).unwrap_or(0.0);
                let y: f64 = toks.next().and_then(|v| v.parse().ok()).unwrap_or(0.0);
                out.push((cur, (x, y))); cur = (x, y);
            }
            "C" => {
                let mut ns = [0.0f64; 6];
                for k in 0..6 { ns[k] = toks.next().and_then(|v| v.parse().ok()).unwrap_or(0.0); }
                let (p0, mut prev) = (cur, cur);
                for i in 1..=segs.max(1) {
                    let u = i as f64 / segs.max(1) as f64;
                    let mu = 1.0 - u;
                    let px = mu*mu*mu*p0.0 + 3.0*mu*mu*u*ns[0] + 3.0*mu*u*u*ns[2] + u*u*u*ns[4];
                    let py = mu*mu*mu*p0.1 + 3.0*mu*mu*u*ns[1] + 3.0*mu*u*u*ns[3] + u*u*u*ns[5];
                    out.push((prev, (px, py)));
                    prev = (px, py);
                }
                cur = (ns[4], ns[5]);
            }
            "Z" => { out.push((cur, start)); cur = start; }
            _ => {}
        }
    }
    out
}

/// 把 Part 转成线段集合（供 evidence 的确定性光栅化与障碍 bbox 使用）。
pub fn to_segments(parts: &[Part]) -> Vec<((f64,f64),(f64,f64))> {
    let mut out = Vec::new();
    for part in parts {
        if let Shape::Cubic { d, closed } = &part.shape {
            let mut segs = flatten_cubic_str(d, 16);
            if *closed && !d.contains('Z') {
                if let (Some(first), Some(last)) = (segs.first(), segs.last()) {
                    segs.push((last.1, first.0));
                }
            }
            out.extend(segs);
            continue;
        }
        let pts: Vec<[f64;2]> = match &part.shape {
            Shape::Line(a,b) => vec![*a,*b],
            Shape::Poly(v) | Shape::Polygon(v) => v.clone(),
            Shape::Ellipse{cx,cy,rx,ry,rot} => {
                let (co,si) = (rot.cos(), rot.sin());
                (0..64).map(|i| { let t = i as f64/64.0*std::f64::consts::TAU;
                    let (u,w) = (rx*t.cos(), ry*t.sin());
                    [*cx + u*co - w*si, *cy + u*si + w*co] }).collect()
            }
            Shape::Cubic { .. } => unreachable!(),
        };
        if pts.is_empty() { continue; }
        for w in pts.windows(2) { out.push(((w[0][0],w[0][1]),(w[1][0],w[1][1]))); }
        if matches!(&part.shape, Shape::Polygon(_) | Shape::Ellipse{..}) {
            if let (Some(&a), Some(&b)) = (pts.first(), pts.last()) {
                out.push(((a[0],a[1]),(b[0],b[1])));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn known_labels_produce_real_geometry() {
        let f = Frame { x0: 0., y0: 0., x1: 100., y1: 100. };
        for label in ["船体/舷弧","救生圈","阿里巴巴","兔子","乌龟","山洞/芝麻开门","四十大盗与油罐","树林","大山","球冠示意","毛驴","仿真毛驴侧视"] {
            let parts = motif(label, &f);
            assert!(!parts.is_empty());
            let segs = to_segments(&parts);
            assert!(segs.len() >= 4, "{} 只有 {} 段", label, segs.len());
            for s in &segs {
                assert!(s.0.0 >= -1.0 && s.0.0 <= 101.0 && s.1.0 >= -1.0 && s.1.0 <= 101.0);
            }
        }
    }
    #[test]
    fn unknown_label_falls_back_to_dashed_box() {
        let f = Frame { x0: 10., y0: 20., x1: 60., y1: 90. };
        let parts = motif("未知物件", &f);
        assert_eq!(parts.len(), 1);
        assert_eq!(parts[0].style, Style::Dashed);
        assert_eq!(to_segments(&parts).len(), 4);
    }
    #[test]
    fn scaling_is_linear() {
        let a = motif("兔子", &Frame{x0:0.,y0:0.,x1:10.,y1:10.});
        let b = motif("兔子", &Frame{x0:0.,y0:0.,x1:100.,y1:100.});
        let (sa, sb) = (to_segments(&a), to_segments(&b));
        assert_eq!(sa.len(), sb.len());
        assert!((sb[0].0.0 - sa[0].0.0*10.0).abs() < 1e-6);
    }
}
