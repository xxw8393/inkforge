//! assembly: 参数化装配（port/datum 端口吸附）与工程标注增强（DXF HATCH / DIMENSION）。

#[derive(Clone, Debug, PartialEq)]
pub struct Port {
    pub name: String,
    pub x: f64,
    pub y: f64,
    pub angle_deg: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub id: String,
    pub x: f64,
    pub y: f64,
    pub angle_deg: f64,
    pub ports: Vec<Port>,
}

impl Part {
    pub fn port_world(&self, name: &str) -> Option<(f64, f64, f64)> {
        let p = self.ports.iter().find(|p| p.name == name)?;
        let rad = self.angle_deg.to_radians();
        let (co, si) = (rad.cos(), rad.sin());
        let wx = self.x + p.x * co - p.y * si;
        let wy = self.y + p.x * si + p.y * co;
        Some((wx, wy, self.angle_deg + p.angle_deg))
    }
}

/// 将 `child` 的 `child_port` 精确吸附到 `parent` 的 `parent_port`，返回是否成功。
pub fn snap_part_to_port(parent: &Part, parent_port: &str, child: &mut Part, child_port: &str) -> bool {
    let Some((tx, ty, tang)) = parent.port_world(parent_port) else { return false };
    let Some(cp) = child.ports.iter().find(|p| p.name == child_port) else { return false };
    child.angle_deg = tang - cp.angle_deg;
    let rad = child.angle_deg.to_radians();
    let (co, si) = (rad.cos(), rad.sin());
    let rx = cp.x * co - cp.y * si;
    let ry = cp.x * si + cp.y * co;
    child.x = tx - rx;
    child.y = ty - ry;
    true
}

/// 生成 DXF 线性尺寸标注片段（含原生 DIMENSION 标记与测量值）。
pub fn dxf_dimension_linear(layer: &str, x1: f64, y1: f64, x2: f64, y2: f64, offset: f64) -> String {
    let val = (x2 - x1).hypot(y2 - y1);
    let my = y1.max(y2) + offset;
    let mx = (x1 + x2) * 0.5;
    format!(
        "0\nDIMENSION\n8\n{layer}\n10\n{mx:.3}\n20\n{my:.3}\n30\n0.0\n\
         13\n{x1:.3}\n23\n{y1:.3}\n33\n0.0\n\
         14\n{x2:.3}\n24\n{y2:.3}\n34\n0.0\n\
         70\n32\n1\n{val:.1}\n"
    )
}

/// 生成 DXF 矩形 45° 剖面线片段（原生 HATCH 实体）。
pub fn dxf_hatch_rect(layer: &str, min_x: f64, min_y: f64, max_x: f64, max_y: f64, spacing: f64) -> String {
    format!(
        "0\nHATCH\n8\n{layer}\n10\n0.0\n20\n0.0\n30\n0.0\n2\nANSI31\n70\n0\n71\n0\n91\n1\n\
         92\n2\n72\n0\n73\n1\n93\n4\n\
         10\n{min_x:.3}\n20\n{min_y:.3}\n\
         10\n{max_x:.3}\n20\n{min_y:.3}\n\
         10\n{max_x:.3}\n20\n{max_y:.3}\n\
         10\n{min_x:.3}\n20\n{max_y:.3}\n\
         97\n0\n75\n0\n76\n1\n52\n45.0\n41\n{spacing:.3}\n"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snaps_bolt_to_flange_port_and_emits_dxf_annotations() {
        let flange = Part {
            id: "flange_1".into(),
            x: 100.0,
            y: 200.0,
            angle_deg: 0.0,
            ports: vec![Port { name: "bolt_hole_0".into(), x: 32.0, y: 0.0, angle_deg: 0.0 }],
        };
        let mut bolt = Part {
            id: "bolt_1".into(),
            x: 0.0,
            y: 0.0,
            angle_deg: 45.0,
            ports: vec![Port { name: "shank_axis".into(), x: 0.0, y: -5.0, angle_deg: 0.0 }],
        };
        assert!(snap_part_to_port(&flange, "bolt_hole_0", &mut bolt, "shank_axis"));
        assert!((bolt.x - 132.0).abs() < 1e-6);
        assert!((bolt.y - 205.0).abs() < 1e-6);

        let dim = dxf_dimension_linear("DIM", 0.0, 0.0, 120.0, 0.0, 15.0);
        assert!(dim.contains("DIMENSION") && dim.contains("120.0"));
        let hatch = dxf_hatch_rect("HATCH", 0.0, 0.0, 40.0, 20.0, 4.0);
        assert!(hatch.contains("HATCH") && hatch.contains("ANSI31"));
    }
}
