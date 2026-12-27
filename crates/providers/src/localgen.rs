//! localgen: 局部生成的确定性降级实现（不依赖扩散模型）。
//! 在区域蒙版内按 seed 程序化铺矢量图元：山(三角形)、树(椭圆+树干)、云(折线)。
//! 输出仍是标准命令批次，受 region 契约校验；同 seed 同意图永远同一结果。

use crate::{LlmProvider, ProviderError};
use ink_core::BBox;

#[derive(Clone, Debug)]
pub struct LocalGenProvider { pub seed: u64 }

impl Default for LocalGenProvider { fn default() -> Self { LocalGenProvider { seed: 20261227 } } }

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((self.0 >> 11) as f64) / (1u64 << 53) as f64
    }
    fn range(&mut self, a: f64, b: f64) -> f64 { a + (b - a) * self.next() }
}

/// 从 state 摘要里解析第一个区域蒙版：regions=[名称:x0,y0,x1,y1;...]
pub fn parse_region(state: &str) -> Option<(String, BBox)> {
    let seg = state.split(';').find(|p| p.starts_with("regions="))?;
    let inner = seg.strip_prefix("regions=")?.trim_start_matches('[').trim_end_matches(']');
    let entry = inner.split(';').next()?;
    let mut kv = entry.splitn(2, ':');
    let name = kv.next()?.to_string();
    let nums: Vec<f64> = kv.next()?.split(',').filter_map(|x| x.parse().ok()).collect();
    if name.is_empty() || nums.len() != 4 { return None; }
    Some((name, BBox { min_x: nums[0], min_y: nums[1], max_x: nums[2], max_y: nums[3] }))
}

pub fn generate(intent: &str, region: &str, b: BBox, revision: u64, seed: u64) -> Result<String, ProviderError> {
    let want_forest = intent.contains("树林") || intent.contains("树");
    let want_mountain = intent.contains("大山") || intent.contains("山");
    if !want_forest && !want_mountain { return Err(ProviderError::BadOutput("意图未命中局部生成模板".into())); }
    let mut rng = Rng(seed ^ intent.len() as u64);
    let w = b.max_x - b.min_x; let h = b.max_y - b.min_y;
    let mut cmds: Vec<String> = Vec::new();
    // 必须显式指定生成图层，绝不静默回落 "default"（那正是山/树重复叠加的漏口）
    let layer = intent.split_whitespace().find_map(|t| t.strip_prefix("layer="))
        .ok_or_else(|| ProviderError::BadOutput("局部生成必须显式指定 layer=xxx".into()))?;
    if layer == "default" {
        return Err(ProviderError::BadOutput("不得向 default 层局部生成".into()));
    }
    cmds.push(format!(r#"{{"op":"replace_region","region":"{}","layer":"{}"}}"#, region, layer));
    let add = |cmds: &mut Vec<String>, shape: &str, rest: String, expl: &str| {
        cmds.push(format!(
            r#"{{"op":"add_object","shape":"{}",{},"layer":"{}","region":"{}","origin":"geometric","confidence":1.0,"locked":true,"explanation":"{}"}}"#,
            shape, rest, layer, region, expl));
    };
    // 山：宽矮一些，避免细长锥形；记录峰顶带，供树避让
    let mut peaks: Vec<(f64, f64, f64)> = Vec::new(); // (cx, hw, peak_y)
    if want_mountain {
        let n = if intent.contains("群山") { 2 } else { 1 };
        for i in 0..n {
            let cx = b.min_x + w * (i as f64 + 0.5) / n as f64;
            let hw = (w / n as f64) * rng.range(0.40, 0.48);
            let base = b.min_y + h * rng.range(0.62, 0.72);
            let peak = b.min_y + h * rng.range(0.24, 0.36);
            let rest = format!(r#""vertices":[[{:.2},{:.2}],[{:.2},{:.2}],[{:.2},{:.2}]]"#,
                (cx - hw).max(b.min_x), base, cx, peak, (cx + hw).min(b.max_x), base);
            add(&mut cmds, "triangle", rest, "程序化局部生成：山体轮廓（seed 确定性）");
            peaks.push((cx, hw, peak));
        }
    }
    if want_forest {
        let n = if intent.contains("一片") || intent.contains("树林") { 5 } else { 3 };
        // 泊松式拒绝采样：树彼此不重叠，也不压在山峰上
        let mut trees: Vec<(f64, f64, f64, f64)> = Vec::new(); // (r, cx, cy, trunk_end)
        let mut tries = 0;
        while trees.len() < n && tries < n * 20 {
            tries += 1;
            let r = h.min(w) * rng.range(0.045, 0.07);
            let cx = b.min_x + w * rng.range(r / w + 0.02, 1.0 - r / w - 0.02);
            let cy = b.min_y + h * rng.range(0.66, 0.80);  // 山脚前景带
            let trunk_end = (cy + r * 1.8).min(b.max_y - 1.0);
            let clashes = trees.iter().any(|&(r2, x2, y2, _)| {
                ((cx - x2).powi(2) + (cy - y2).powi(2)).sqrt() < 1.25 * (r + r2)
            });
            let on_peak = peaks.iter().any(|&(px, hw, py)| (cx - px).abs() < hw * 0.8 && cy - r * 1.8 < py + h * 0.25);
            if clashes || on_peak { continue; }
            trees.push((r, cx, cy, trunk_end));
        }
        trees.sort_by(|a, b| a.2.partial_cmp(&b.2).unwrap()); // 按脚底 y：远的先画
        for (r, cx, cy, trunk_end) in trees {
            let crown = format!(r#""vertices":[[{:.2},{:.2}],[{:.2},{:.2}],[{:.2},{:.2}]]"#,
                cx, cy - r * 1.8, (cx - r).max(b.min_x), cy + r * 0.4, (cx + r).min(b.max_x), cy + r * 0.4);
            add(&mut cmds, "triangle", crown, "程序化局部生成：树冠（seed 确定性）");
            let trunk = format!(r#""from":[{:.2},{:.2}],"to":[{:.2},{:.2}]"#,
                cx, cy + r * 0.4, cx, trunk_end);
            add(&mut cmds, "line", trunk, "程序化局部生成：树干");
        }
    }
    if cmds.len() > 256 { cmds.truncate(256); }
    Ok(format!(r#"{{"request_id":"localgen-{}-{}","revision":{},"commands":[{}]}}"#,
               seed, revision, revision, cmds.join(",")))
}

impl LlmProvider for LocalGenProvider {
    fn name(&self) -> &str { "localgen" }
    fn plan(&self, intent: &str, state: &str) -> Result<String, ProviderError> {
        let (name, bbox) = parse_region(state).ok_or(ProviderError::Unavailable)?;
        let rev = state.split(';').find_map(|p| {
            let mut kv = p.splitn(2, '=');
            if kv.next() == Some("revision") { kv.next()?.parse().ok() } else { None }
        }).unwrap_or(0);
        generate(intent, &name, bbox, rev, self.seed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_region_from_summary() {
        let s = "revision=3;layers=[default,背景];objects=[];regions=[背景区:200,150,700,500]";
        let (n, b) = parse_region(s).unwrap();
        assert_eq!(n, "背景区");
        assert_eq!(b.max_x, 700.0);
    }
    #[test]
    fn deterministic_and_bounded() {
        let b = BBox { min_x: 200., min_y: 150., max_x: 700., max_y: 500. };
        let a = generate("补一片树林和大山 layer=背景生成", "背景区", b, 3, 42).unwrap();
        let c = generate("补一片树林和大山 layer=背景生成", "背景区", b, 3, 42).unwrap();
        assert_eq!(a, c);
        assert!(a.contains("\"revision\":3"));
        assert!(a.contains("triangle") && a.contains("line"));
        assert!(a.contains("\"op\":\"replace_region\""));
        assert!(a.contains("\"region\":\"背景区\""));
        assert!(a.contains("\"layer\":\"背景生成\""));
        assert!(generate("补一片树林和大山", "背景区", b, 3, 42).is_err());
    }
}
