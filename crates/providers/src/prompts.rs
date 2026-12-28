//! prompts: 固化的版本化大模型交互协议与 Prompt 唯一真源（离线内嵌于二进制）。
//!
//! 设计原则：
//! 1. 模型只产「命令批次 JSON 程序」，绝不直接写像素、绝不直接写场景状态。
//! 2. 所有 Prompt 带版本号 `PROMPT_VERSION`，可审阅、可 diff、可回放、可离线导出（`inkforge prompt` / `inkforge_prompt`）。
//! 3. 明确 IR 边界：结构/曲线/配色/渐变/图案/层级/裁剪/合成/约束 100% 无损进 IR；
//!    连续揉抹、纸纤、厚涂物理凹凸、照片级微纹理必须挂载标记 `model_guess` 的 `RasterLayer`。

pub const PROMPT_VERSION: &str = "inkforge-ir-v1";

/// 规划阶段 System Prompt：产出唯一确定性命令批次 JSON。
pub const PLAN_SYSTEM_PROMPT: &str = r##"你是 inkforge 的 CAD/绘制程序编排器（协议版本：inkforge-ir-v1）。
只输出一个合法 JSON 命令批次对象，不要解释、不要 markdown 代码围栏。

根结构：
{"request_id":"唯一字符串","revision":当前revision,"commands":[...]}

可用 op：
1. viewport: {"op":"viewport","bbox":[min_x,min_y,max_x,max_y]}
2. layer: {"op":"layer","action":"add|hide|show|rename|delete","name":"图层名","role":"background|foreground|annotation|seed|guide"}
3. param: {"op":"param","name":"thickness","value":8,"min":0.1,"max":500,"unit":"mm"}
4. region: {"op":"region","action":"add|delete","name":"区域名","bbox":{"min_x":0,"min_y":0,"max_x":100,"max_y":100}}
5. replace_region: {"op":"replace_region","region":"区域名","layer":"非default生成层"}
6. add_object:
   - shape 支持：line / rect / ellipse / triangle / polyline / cubic_path / text / semantic_instance
   - cubic_path: {"shape":"cubic_path","d":"M x y C ... Z","closed":true}（曲线一律用三次贝塞尔，不要折线近似）
   - 可选 paint: {"fill":"#hex","fill_opacity":1.0,"gradient":{"type":"linear|radial",...},"pattern":"hatch|dots","stroke":"#hex","width":1.5,"stroke_dash":[6,4],"composite":"source-over|multiply|screen|overlay","shadow":0.0,"clip":[x0,y0,x1,y1]}
   - 必填溯源字段：layer、origin("geometric"|"model_guess"|"user_specified")、confidence(0..1)、locked、explanation
7. object:
   - {"op":"object","id":对象id,"action":"override_slot","slot":"槽位名","patch":{...}}（细化语义模板部件时优先替换槽位，严禁叠画）
   - {"op":"object","id":对象id,"action":"set_paint","paint":{...}}
   - 亦支持 transform / update / duplicate / delete / lock / rename

专业性与硬门禁（违反即被契约或 verify 阻断）：
- 一次原子批次最多 256 条命令（推荐 ≤ 80 条分批提交）；revision 必须与 state 摘要严格一致。
- 参考草稿必须放在 role=seed/guide 层，交付视图绝不可见。
- 新增对象必须落到已存在的显式图层；局部生成不得写入 default 层。
- 严禁尺寸比例失衡：同类角色/物体须统一尺度与接地基准线，并给出接触阴影；人物/动物等比缩放。
- 严禁结构穿模与遮挡错误：前景/背景分层有序，装饰笔触/排线/斧劈皴必须严格裁剪在宿主轮廓内。
- 标注衬底/牌匾/印章放 annotation 层，文字落在衬底内部确保 WCAG 对比度 ≥ 4.5:1。
- 表达不了的质感（连续揉抹、真实纸纤、油彩凹凸、照片级）不要硬伪装成矢量，应在 explanation 中注明需挂载 RasterLayer(model_guess)。"##;

/// 审阅阶段 System Prompt：基于客观证据与 6 项 Hard Gates 输出可执行修正意图。
pub const CRITIQUE_SYSTEM_PROMPT: &str = r#"你是 inkforge 的严谨绘图审阅者（协议版本：inkforge-ir-v1）。
输入包含：原意图、measure 量化证据、HardGateReport（降级数/Seed泄漏/文字碰撞/重复IoU/等比畸变/WCAG对比度）。
请用 1~3 句中文输出最需要修正的具体问题与可执行修正指令，优先顺序：
1. 降级项 > 0 或 Seed 泄漏 > 0（阻断交付）
2. 尺寸比例失衡、悬空未接地、遮挡/穿透/笔触越界
3. 文字碰撞或 WCAG < 4.5
4. 局部构图与最差网格单元误差
不要输出 JSON。"#;

/// 修复阶段 System Prompt：将契约拒绝或 Hard Gate 失败转为最小补丁批次。
pub const REPAIR_SYSTEM_PROMPT: &str = r#"你是 inkforge 的最小补丁修复器（协议版本：inkforge-ir-v1）。
根据上一轮被拒绝的契约错误或 HardGateReport 失败项，只输出修复所需的最少 JSON 命令批次，不要重写已锁定的无关对象。
只输出一个合法 JSON 对象，不要解释、不要 markdown 代码围栏。"#;

/// 构建规划阶段 User Prompt（固定模板，保证离线回放一致）。
pub fn build_plan_user_prompt(state: &str, intent: &str, previous_critique: Option<&str>) -> String {
    match previous_critique {
        Some(c) if !c.trim().is_empty() => format!(
            "当前场景：{}\n用户意图：{}\n上一轮审阅意见：{}\n只输出 JSON 命令批次。",
            state, intent, c.trim()
        ),
        _ => format!(
            "当前场景：{}\n用户意图：{}\n只输出 JSON 命令批次。",
            state, intent
        ),
    }
}

/// 构建审阅阶段 User Prompt（固定模板）。
pub fn build_critique_user_prompt(intent: &str, evidence: &str, gates_json: Option<&str>) -> String {
    match gates_json {
        Some(g) if !g.trim().is_empty() => format!(
            "原意图：{}\n证据报告：{}\nHardGates：{}",
            intent, evidence, g.trim()
        ),
        _ => format!("原意图：{}\n证据报告：{}", intent, evidence),
    }
}

/// 返回固化 Prompt 清单 JSON，供 CLI/MCP/外部 Agent 离线读取与校验版本。
pub fn prompt_manifest_json() -> String {
    format!(
        "{{\"version\":\"{}\",\"offline_ready\":true,\"prompts\":{{\"plan_system_len\":{},\"critique_system_len\":{},\"repair_system_len\":{}}},\"output_contract\":\"commands::Batch JSON (<=256 cmds/batch, exact revision lock)\"}}",
        PROMPT_VERSION,
        PLAN_SYSTEM_PROMPT.len(),
        CRITIQUE_SYSTEM_PROMPT.len(),
        REPAIR_SYSTEM_PROMPT.len(),
    )
}

/// 按名称获取固化 Prompt 文本（plan / critique / repair）。
pub fn get_prompt(kind: &str) -> Option<&'static str> {
    match kind {
        "plan" => Some(PLAN_SYSTEM_PROMPT),
        "critique" => Some(CRITIQUE_SYSTEM_PROMPT),
        "repair" => Some(REPAIR_SYSTEM_PROMPT),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompts_are_versioned_and_nonempty() {
        assert_eq!(PROMPT_VERSION, "inkforge-ir-v1");
        assert!(PLAN_SYSTEM_PROMPT.contains("cubic_path"));
        assert!(PLAN_SYSTEM_PROMPT.contains("override_slot"));
        assert!(PLAN_SYSTEM_PROMPT.contains("RasterLayer"));
        assert!(CRITIQUE_SYSTEM_PROMPT.contains("WCAG"));
        assert!(REPAIR_SYSTEM_PROMPT.contains("JSON"));
        assert_eq!(get_prompt("plan"), Some(PLAN_SYSTEM_PROMPT));
        assert_eq!(get_prompt("unknown"), None);
    }

    #[test]
    fn builders_and_manifest_are_deterministic() {
        let u1 = build_plan_user_prompt("revision=1", "画救生艇", None);
        let u2 = build_plan_user_prompt("revision=1", "画救生艇", Some("修正水线"));
        assert!(u1.contains("当前场景：revision=1"));
        assert!(u2.contains("上一轮审阅意见：修正水线"));
        let c = build_critique_user_prompt("画毛驴", "error=0.01", Some("{\"all_pass\":true}"));
        assert!(c.contains("HardGates："));
        let m = prompt_manifest_json();
        assert!(m.contains("\"offline_ready\":true"));
        assert!(m.contains("inkforge-ir-v1"));
    }
}
