# LLM 交互协议与离线 Prompt（`inkforge-ir-v1`）

本文档与二进制内嵌真源 `crates/providers/src/prompts.rs` 一一对应，确保**离线可用、版本可审阅、交互可复现**。

## 1. 离线能力边界

| 能力 | 离线状态 | 说明 |
|---|---|---|
| 手绘种子规整 / 手势识别 / 中文识别 | **完全离线** | 纯确定性算法，零模型 |
| 语义模板 `motifs` / 布局避让 `layout` / 工程四视图 `drawing` | **完全离线** | 纯 Rust 零依赖 |
| 无损 `DisplayList IR` → `tiny-skia` / `resvg` / `DXF` | **完全离线** | `cargo test --offline` 通过 |
| 3D 放样 `mesh3d::loft` → `STEP`/`STL`/`OBJ`/`orbit` | **完全离线** | 水密封闭流形，`χ=2` |
| 局部生成 `LocalGenProvider` / 审阅 `LocalCritic` | **完全离线** | 确定性 seed + 规则回退 |
| 大模型规划/审阅 (`CurlProvider`) | **可选联网 / 可接本地 Ollama** | 默认 `INKFORGE_ENDPOINT=http://127.0.0.1:11434/v1/chat/completions` 即可完全离线；不可用时自动降级到 `LocalProvider` |
| 交互式 3D 查看器 `output/lifeboat_3d_viewer.html` | **完全离线** | 零外部 CDN/JS 依赖 |

## 2. 离线获取固化 Prompt（CLI / MCP）

```bash
# CLI 查看版本清单与正文
./target/debug/inkforge prompt manifest
./target/debug/inkforge prompt plan
./target/debug/inkforge prompt critique
./target/debug/inkforge prompt repair
```

MCP 工具：`inkforge_prompt`（参数 `kind`: `"manifest" | "plan" | "critique" | "repair"`）。

## 3. 固化的交互循环（`plan → apply → measure → critique → undo/keep`）

1. **输入上下文**：`state_summary_ex(revision, layers, objects, regions)`（只给当前决策所需的最小摘要，不传整张图）。
2. **输出契约**：`commands::Batch` JSON，**只产程序、永不产像素**；单批 `≤ 256` 条（推荐 `≤ 80` 条），必须匹配当前 `revision` 锁。
3. **自动降级**：`plan_with_fallback(primary, &LocalProvider, intent, state)`，超时或失败永不阻塞绘制。
4. **硬门禁评分**：`HardGateReport`（降级全零 / Seed 泄漏 0 / 文字碰撞 0 / 重复 IoU>0.65 为 0 / 等比畸变 ≤1.01 / WCAG ≥4.5）接入 `critic::run_loop`，变差即自动 `undo()` 回滚。

## 4. 三大 Prompt 角色（真源：`crates/providers/src/prompts.rs`）

- **`PLAN_SYSTEM_PROMPT`**：约束 `cubic_path`、`paint`、`viewport`、`layer role`、`override_slot`、`origin=model_guess`、接地/同尺度/遮挡/不越界，并明确 `RasterLayer` 边界。
- **`CRITIQUE_SYSTEM_PROMPT`**：按「降级/Seed 泄漏 → 比例/接地/遮挡/穿透 → 文字碰撞/WCAG → 局部构图」优先级输出 1~3 句可执行中文修正意图。
- **`REPAIR_SYSTEM_PROMPT`**：针对契约拒绝或 Hard Gate 失败输出最小 JSON 补丁批次。
