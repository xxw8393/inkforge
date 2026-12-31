//! providers: 大模型对接作为可插拔插件。
//! Provider 只产出「程序 / 命令批次文本」，绝不直接写场景状态。
//! 全部实现都允许失败：调用方负责超时、降级、来源标记。

pub mod critic;
pub mod flywheel;
pub mod http;
pub mod localgen;
pub mod prompts;
pub mod schema;

#[derive(Clone, Debug, PartialEq)]
pub enum ProviderError { Unavailable, Timeout, Cancelled, BadOutput(String) }

impl std::fmt::Display for ProviderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { write!(f, "{:?}", self) }
}
impl std::error::Error for ProviderError {}

/// 与 Recognizer 平级：Recognizer 出「这是什么」，Provider 出「接下来执行什么」。
pub trait LlmProvider {
    fn name(&self) -> &str;
    /// intent: 自然语言意图；state: 当前场景摘要（参数表、图层、对象 id/标签、revision）
    /// 返回：命令批次 JSON 文本（由 commands::Batch::from_json 校验执行）
    fn plan(&self, intent: &str, state: &str) -> Result<String, ProviderError>;
    /// 可选：拿渲染/measure 证据做 critic，返回修订意图
    fn critique(&self, _evidence: &str, _intent: &str) -> Result<String, ProviderError> {
        Err(ProviderError::Unavailable)
    }
}

/// 降级实现：离线 / 未配 key / 预算耗尽时的确定性本地 provider。
/// 它不调用任何模型，只按意图里点名的模板（内置 / 预置 / 用户库，名字或关键词）产出受约束的命令模板。
pub struct LocalProvider;

impl LlmProvider for LocalProvider {
    fn name(&self) -> &str { "local-deterministic" }
    fn plan(&self, intent: &str, state: &str) -> Result<String, ProviderError> {
        let rev = extract_revision(state);
        let names = motifs::mentioned(intent);
        let labels: Vec<&str> = names.iter().map(|s| s.as_str()).collect();
        if labels.is_empty() { return Err(ProviderError::BadOutput("意图未点名模板库里的任何模板".into())); }
        // 同 revision 下意图（含上一轮审阅意见）不同即视为新请求；完全相同则由幂等闸拒绝
        let req = format!("local-{}-{:08x}-{}", rev, fnv1a(intent), labels.join("-"));
        let region = extract_list(state, "regions").into_iter()
            .filter_map(|r| r.split(':').next().map(|s| s.to_string()))
            .find(|name| intent.contains(name.as_str()));
        let cmds = match region {
            Some(region) => vec![local_compose(rev, &region, &extract_list(state, "layers"), &labels, motifs::tether::lead_intent(intent), motifs::tether::act_intents(intent))],
            None => labels.iter().map(|label| format!(
                r#"{{"op":"add_object","shape":"semantic_instance","label":"{}","bbox":{{"min_x":0,"min_y":0,"max_x":40,"max_y":40}},"layer":"default","origin":"user_specified","confidence":1.0,"locked":true,"explanation":"用户语言意图：{}"}}"#,
                label, label)).collect(),
        };
        Ok(format!(r#"{{"request_id":"{}","revision":{},"commands":[{}]}}"#, req, rev, cmds.join(",")))
    }
}

/// 区域内的确定性关系构图：部件同尺度、底边对齐、等间距，坐标交给求解器。
fn local_compose(rev: u64, region: &str, layers: &[String], labels: &[&str], lead: Option<(String, String)>, acts: Vec<(&str, String, String)>) -> String {
    let layer = ["背景", "background", "bg"].iter()
        .find(|l| layers.iter().any(|x| x == *l)).copied().unwrap_or("default");
    let names: Vec<String> = labels.iter().map(|l| format!("{}@{}", l, rev)).collect();
    // 人与动物（标称 ≤3 米）同场按真实身高成比例：最高者 h=70，其余由 true_scale 推出
    let real: Vec<usize> = (0..labels.len()).filter(|&i| motifs::height_of(labels[i]).is_some_and(|h| h <= 3.0)).collect();
    let scaled = real.len() >= 2;
    let tallest = real.iter().copied().max_by(|&a, &b| motifs::height_of(labels[a]).partial_cmp(&motifs::height_of(labels[b])).unwrap());
    let parts: Vec<String> = labels.iter().zip(&names).enumerate().map(|(i, (l, n))| {
        let h = if scaled && real.contains(&i) && Some(i) != tallest { String::new() } else { r#","h":70"#.to_string() };
        format!(r#"{{"name":"{}","shape":"motif","label":"{}"{}}}"#, n, l, h)
    }).collect();
    let mut rels: Vec<String> = Vec::new();
    if let (true, Some(t)) = (scaled, tallest) {
        let items = std::iter::once(t).chain(real.iter().copied().filter(|&i| i != t))
            .map(|i| format!("\"{}\"", names[i])).collect::<Vec<_>>().join(",");
        rels.push(format!(r#"{{"rel":"true_scale","items":[{}]}}"#, items));
    }
    let find = |n: &str| labels.iter().position(|l| *l == n);
    let acts: Vec<(&str, usize, usize)> = acts.iter().filter_map(|(k, a, b)| Some((*k, find(a)?, find(b)?))).collect();
    if !acts.is_empty() {
        // 互动的一组当一个整体：从左到右依次排开，被托着、被拿着的不另占位
        let mut all: Vec<(&str, usize, usize)> = lead.iter().filter_map(|(a, b)| Some(("lead", find(a)?, find(b)?))).collect();
        all.extend(acts.iter().copied());
        for (k, a, b) in &all { rels.push(format!(r#"{{"rel":"{}","a":"{}","b":"{}"{}}}"#, k, names[*a], names[*b], if matches!(*k, "ride" | "sit_on" | "hold") { "" } else { r#","side":"right""# })); }
        let mut seen: Vec<usize> = Vec::new();
        let mut prev: Option<usize> = None;
        let mut foot: Option<usize> = None;
        for &(_, a, b) in &all { if seen.contains(&a) && seen.contains(&b) { continue; }
            let start = if seen.contains(&a) { a } else if seen.contains(&b) { b } else { a };
            // 沿关系走遍这一组
            let mut group = vec![start]; let mut ends = (start, start); let mut i = 0;
            while i < group.len() {
                let cur = group[i]; i += 1;
                for (k, x, y) in all.iter().filter(|(_, x, y)| *x == cur || *y == cur) {
                    let o = if *x == cur { *y } else { *x };
                    if group.contains(&o) { continue; }
                    group.push(o);
                    if matches!(*k, "ride" | "sit_on") { if ends.0 == *x { ends.0 = *y; } if ends.1 == *x { ends.1 = *y; } }
                    else if *k != "hold" { if *x == cur { ends.1 = *y } else { ends.0 = *x } }
                }
            }
            seen.extend(&group);
            match prev {
                Some(p) => rels.push(format!(r#"{{"rel":"right_of","a":"{}","b":"{}","gap":24}}"#, names[ends.0], names[p])),
                None => { rels.push(format!(r#"{{"rel":"center_in","a":"{}","b":"{}"}}"#, names[ends.0], region)); foot = Some(ends.0); }
            }
            let f = foot.unwrap_or(ends.0);
            if f != ends.0 { rels.push(format!(r#"{{"rel":"align","items":["{}","{}"],"edge":"bottom"}}"#, names[f], names[ends.0])); }
            prev = Some(ends.1);
        }
        for i in (0..names.len()).filter(|i| !seen.contains(i)) {
            rels.push(format!(r#"{{"rel":"right_of","a":"{}","b":"{}","gap":24}}"#, names[i], names[prev.unwrap_or(0)]));
            rels.push(format!(r#"{{"rel":"align","items":["{}","{}"],"edge":"bottom"}}"#, names[foot.unwrap_or(0)], names[i]));
            prev = Some(i);
        }
    } else { rels.push(format!(r#"{{"rel":"center_in","a":"{}","b":"{}"}}"#, names[0], region)); }
    if acts.is_empty() && names.len() > 1 {
        let items = names.iter().map(|n| format!("\"{}\"", n)).collect::<Vec<_>>().join(",");
        rels.push(format!(r#"{{"rel":"align","items":[{}],"edge":"bottom"}}"#, items));
        let pair = lead.and_then(|(a, b)| Some((labels.iter().position(|l| *l == a)?, labels.iter().position(|l| *l == b)?)));
        match pair {
            Some((a, b)) => {
                rels.push(format!(r#"{{"rel":"lead","a":"{}","b":"{}"}}"#, names[a], names[b]));
                // 其余部件依次排在这一对的右边
                let mut prev = b;
                for i in (0..names.len()).filter(|&i| i != a && i != b) {
                    rels.push(format!(r#"{{"rel":"right_of","a":"{}","b":"{}","gap":24}}"#, names[i], names[prev]));
                    prev = i;
                }
            }
            None => rels.push(format!(r#"{{"rel":"distribute","items":[{}],"axis":"x","gap":24}}"#, items)),
        }
    }
    format!(
        r#"{{"op":"compose","layer":"{}","region":"{}","origin":"model_guess","confidence":0.75,"locked":true,"explanation":"本地关系构图","parts":[{}],"relations":[{}]}}"#,
        layer, region, parts.join(","), rels.join(","))
}

fn fnv1a(s: &str) -> u32 {
    s.bytes().fold(0x811c_9dc5u32, |h, b| (h ^ b as u32).wrapping_mul(0x0100_0193))
}

/// 取摘要里 `key=[a,b,…]` 的条目（regions 内部以 `;` 分隔）
fn extract_list(state: &str, key: &str) -> Vec<String> {
    let pat = format!("{}=[", key);
    let Some(start) = state.find(&pat).map(|i| i + pat.len()) else { return Vec::new() };
    let body = &state[start..];
    let body = &body[..body.find(']').unwrap_or(body.len())];
    let sep = if key == "regions" { ';' } else { ',' };
    body.split(sep).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()
}

fn extract_revision(state: &str) -> u64 {
    // state 摘要格式："revision=N;layers=...;objects=..."
    state.split(';').find_map(|p| {
        let mut kv = p.splitn(2, '=');
        if kv.next() == Some("revision") { kv.next()?.parse().ok() } else { None }
    }).unwrap_or(0)
}

/// 文件 provider：把外部大模型 / MCP agent 产出的命令批次文件当作插件输入。
pub struct FileProvider { pub path: String }

impl LlmProvider for FileProvider {
    fn name(&self) -> &str { "file" }
    fn plan(&self, _intent: &str, _state: &str) -> Result<String, ProviderError> {
        std::fs::read_to_string(&self.path).map_err(|e| ProviderError::BadOutput(e.to_string()))
    }
}

/// 带降级的调用封装：模型不在热路径，失败即回落，永不阻塞绘制。
pub fn plan_with_fallback<P: LlmProvider>(primary: &P, fallback: &LocalProvider,
                                          intent: &str, state: &str) -> (String, &'static str) {
    match primary.plan(intent, state) {
        Ok(s) => (s, "provider"),
        Err(_) => match fallback.plan(intent, state) {
            Ok(s) => (s, "degraded-local"),
            Err(_) => (String::new(), "no-op"),
        },
    }
}

/// 场景摘要：只给模型当前决策要的那一小块，避免整张图撑爆上下文。
pub fn state_summary(revision: u64, layers: &[String], labels: &[(u64, String)]) -> String {
    format!("revision={};layers=[{}];objects=[{}]", revision, layers.join(","),
            labels.iter().map(|(id, l)| format!("{}:{}", id, l)).collect::<Vec<_>>().join(","))
}

/// 带区域蒙版坐标的摘要，供局部生成 provider 使用。
pub fn state_summary_ex(revision: u64, layers: &[String], labels: &[(u64, String)],
                        regions: &[(String, (f64, f64, f64, f64))]) -> String {
    format!("{};regions=[{}]", state_summary(revision, layers, labels),
            regions.iter().map(|(n, (a, b, c, d))| format!("{}:{},{},{},{}", n, a, b, c, d))
                .collect::<Vec<_>>().join(";"))
}

/// 按用户意图从模板库召回最相关的 top-N 模板（含标称身高、可用姿态与主要槽位），
/// 注入 `state_summary` 以放大本地小模型的模板记忆与一次通过率。
pub fn recall_motifs(intent: &str, max_items: usize) -> Vec<String> {
    let mut names = motifs::mentioned(intent);
    names.truncate(max_items);
    let lib = motifs::library();
    names
        .into_iter()
        .filter_map(|name| {
            let s = lib.iter().find(|item| item.name == name)?;
            let mut tags = Vec::new();
            if let Some(h) = motifs::height_of(&name) {
                tags.push(format!("h={}m", h));
            }
            if motifs::is_riggable(&name) { tags.push("rig=human".into()); }
            if motifs::tether::port(&name, "grip").is_some() { tags.push("grip=hand".into()); }
            if !s.poses.is_empty() {
                tags.push(format!("poses={}", s.poses.join("/")));
            }
            if !s.slots.is_empty() {
                let top_slots: Vec<&str> = s.slots.iter().take(6).map(|x| x.as_str()).collect();
                tags.push(format!("slots={}", top_slots.join("/")));
            }
            if tags.is_empty() {
                Some(s.name.clone())
            } else {
                Some(format!("{}({})", s.name, tags.join(",")))
            }
        })
        .collect()
}

/// 带模板召回的场景摘要：优先把意图命中的模板规格喂给模型，避免模型瞎编模板名或槽位。
pub fn state_summary_with_recall(
    revision: u64,
    layers: &[String],
    labels: &[(u64, String)],
    regions: &[(String, (f64, f64, f64, f64))],
    intent: &str,
) -> String {
    let base = state_summary_ex(revision, layers, labels, regions);
    let recalled = recall_motifs(intent, 5);
    if recalled.is_empty() {
        base
    } else {
        format!("{};recalled_motifs=[{}]", base, recalled.join(";"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn local_provider_is_deterministic_and_degradable() {
        let p = LocalProvider;
        let s = state_summary(2, &["default".into()], &[]);
        let a = p.plan("画个兔子，再加大山和树林", &s).unwrap();
        let b = p.plan("画个兔子，再加大山和树林", &s).unwrap();
        assert_eq!(a, b);
        assert!(a.contains("\"revision\":2"));
        assert!(a.contains("兔子"));
    }
    #[test]
    fn local_provider_emits_relations_inside_named_region() {
        let s = state_summary_ex(4, &["default".into(), "背景".into()], &[],
                                 &[("背景区".into(), (200.0, 150.0, 700.0, 500.0))]);
        let a = LocalProvider.plan("在背景区补一处树林和大山", &s).unwrap();
        assert!(a.contains(r#""op":"compose""#) && a.contains(r#""region":"背景区""#), "{}", a);
        assert!(a.contains(r#""layer":"背景""#) && a.contains(r#""rel":"distribute""#));
        assert!(!a.contains("min_x"), "关系程序不写绝对坐标：{}", a);
        let b = LocalProvider.plan("在背景区补一处树林和大山；上一轮审阅意见：再靠左", &s).unwrap();
        let req = |t: &str| t.split(r#""request_id":""#).nth(1).unwrap().split('"').next().unwrap().to_string();
        assert_ne!(req(&a), req(&b), "意图变化须换 request_id，避免撤销后被幂等闸误拒");
    }
    #[test]
    fn local_compose_program_passes_real_executor() {
        use commands::{Batch, Executor};
        let mut d = ink_core::Document::new();
        let ex = Executor { actor: "test".into() };
        ex.apply(&mut d, &Batch::from_json(r#"{"request_id":"setup","revision":0,"commands":[
            {"op":"layer","action":"add","name":"背景"},
            {"op":"region","action":"add","name":"背景区","bbox":{"min_x":200,"min_y":150,"max_x":700,"max_y":500}}]}"#).unwrap()).unwrap();
        let s = state_summary_ex(d.revision, &d.layers, &[], &[("背景区".into(), (200.0, 150.0, 700.0, 500.0))]);
        let prog = LocalProvider.plan("在背景区补一处树林和大山", &s).unwrap();
        let r = ex.apply(&mut d, &Batch::from_json(&prog).unwrap()).expect("本地 provider 的关系程序必须过契约");
        assert_eq!(r.changed_objects.len(), 2);
    }
    #[test]
    fn recall_summary_lists_pose_slots_and_height_for_mentioned_motifs() {
        let s = state_summary_with_recall(1, &["背景".into()], &[], &[], "画法兰盘和六角螺栓");
        assert!(s.contains("recalled_motifs=["), "{}", s);
        assert!(s.contains("法兰盘") && s.contains("六角螺栓"), "{}", s);
        assert!(s.contains("slots="), "{}", s);
    }

    #[test]
    fn local_provider_sizes_people_and_animals_by_true_height() {
        use commands::{Batch, Executor};
        let mut d = ink_core::Document::new();
        let ex = Executor { actor: "test".into() };
        ex.apply(&mut d, &Batch::from_json(r#"{"request_id":"setup","revision":0,"commands":[
            {"op":"layer","action":"add","name":"背景"},
            {"op":"region","action":"add","name":"背景区","bbox":{"min_x":100,"min_y":100,"max_x":800,"max_y":500}}]}"#).unwrap()).unwrap();
        let s = state_summary_ex(d.revision, &d.layers, &[], &[("背景区".into(), (100.0, 100.0, 800.0, 500.0))]);
        let prog = LocalProvider.plan("在背景区画阿里巴巴牵着毛驴，旁边一只兔子", &s).unwrap();
        assert!(prog.contains("true_scale"), "{}", prog);
        ex.apply(&mut d, &Batch::from_json(&prog).unwrap()).expect("true_scale 程序必须过契约");
        let h = |label: &str| d.objects.values().find(|o| matches!(&o.element, ink_core::Element::SemanticInstance { label: l, .. } if motifs::split_label(l).0 == label))
            .map(|o| commands::compose::visual_bbox(&o.element).height()).unwrap();
        assert_eq!(motifs::tether::tethers(&d).len(), 1, "「牵着」落实成 lead 关系");
        assert!((h("阿里巴巴") - 70.0).abs() < 1e-3 && (h("毛驴") / h("阿里巴巴") - 1.7 / 1.85).abs() < 1e-3 && (h("兔子") / h("阿里巴巴") - 0.35 / 1.85).abs() < 1e-3);
    }
    #[test]
    fn local_provider_acts_out_intent_verbs() {
        use commands::{Batch, Executor};
        let ex = Executor { actor: "test".into() };
        for (intent, rel) in [("阿里巴巴骑着毛驴，旁边一只兔子", "ride"), ("阿里巴巴手握长剑", "hold"), ("大盗追赶阿里巴巴", "chase"),
                              ("阿里巴巴坐在木凳上", "sit_on"), ("阿里巴巴和大盗对峙", "confront")] {
            let mut d = ink_core::Document::new();
            ex.apply(&mut d, &Batch::from_json(r#"{"request_id":"setup","revision":0,"commands":[
                {"op":"region","action":"add","name":"背景区","bbox":{"min_x":100,"min_y":100,"max_x":800,"max_y":500}}]}"#).unwrap()).unwrap();
            let s = state_summary_ex(d.revision, &d.layers, &[], &[("背景区".into(), (100.0, 100.0, 800.0, 500.0))]);
            let prog = LocalProvider.plan(&format!("在背景区画{}", intent), &s).unwrap();
            assert!(prog.contains(&format!(r#""rel":"{}""#, rel)), "{}", prog);
            ex.apply(&mut d, &Batch::from_json(&prog).unwrap()).unwrap_or_else(|e| panic!("{} {}", e, prog));
        }
        assert!(prompts::PLAN_SYSTEM_PROMPT.contains("three_quarter") && prompts::PLAN_SYSTEM_PROMPT.contains("sit_on"));
    }
    #[test]
    fn fallback_never_blocks() {
        struct Dead;
        impl LlmProvider for Dead {
            fn name(&self) -> &str { "dead" }
            fn plan(&self, _: &str, _: &str) -> Result<String, ProviderError> { Err(ProviderError::Timeout) }
        }
        let (out, tag) = plan_with_fallback(&Dead, &LocalProvider, "加个乌龟", "revision=0;layers=[];objects=[]");
        assert_eq!(tag, "degraded-local");
        assert!(out.contains("乌龟"));
    }
    #[test]
    fn local_provider_draws_any_library_template_not_a_fixed_keyword_list() {
        let s = state_summary(0, &["default".into()], &[]);
        assert!(matches!(LocalProvider.plan("画一头骆驼", &s), Err(ProviderError::BadOutput(_))), "库里没有骆驼时才报未命中");
        motifs::register(motifs::MotifDef::from_json(r#"{"name":"骆驼","match":["骆驼","camel"],"base":"毛驴"}"#).unwrap()).unwrap();
        let a = LocalProvider.plan("在沙漠里画一头骆驼，旁边一个山洞和宝箱", &s).unwrap();
        let labels: Vec<&str> = a.split(r#""label":""#).skip(1).map(|t| t.split('"').next().unwrap()).collect();
        assert_eq!(labels, vec!["骆驼", "山洞", "宝箱"], "按出现顺序；「山洞」不被拆成「山」：{}", a);
        commands::Batch::from_json(&a).expect("降级程序须能被契约解析");
    }
}
