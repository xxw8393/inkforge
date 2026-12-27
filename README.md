# InkForge v0.6.0

可控 AI 辅助绘制引擎（Rust 零核心依赖工作区）：**手绘粗糙种子 → 零模型几何规整 → 大模型按程序逐步细化 → 无损 `DisplayList IR` 四路一致输出（Canvas / tiny-skia / resvg SVG / DXF）+ 真 3D 放样 `STEP`/`STL`/`OBJ`**。

> 核心原则：**模型产程序，内核做执行，IR 做契约，报告做证伪。**
> 任何尺寸比例不一、结构穿模、遮挡错误、文字碰撞、降级损耗都应被显式拦截，而不是靠人眼猜。

## v0.6.0 核心变更

- **GB/T 风格第一角法工程四视图（`exporters::drawing`）**：双层图框 + 分区刻度、统一比例（长对正、高平齐、宽相等 + 45° 斜线辅助）、延伸界线 + 正确朝向实心箭头 + 白底避让、中心点划线、第一角法投影符号标题栏。
- **水密双壳 3D 放样船壳（`mesh3d::loft`）**：从侧视舷弧/龙骨 + 俯视船宽 + U 型横剖面放样重建带真实壁厚 `t=8mm` 的封闭 2-流形实体（`V=546, E=1632, F=1088, χ=2, boundary=0, non_manifold=0`），导出 **AP203 `STEP`（回读 `Pass`，`rel_err=2.70e-9`）/ `STL` / `OBJ`** 及正交 orbit 视图；修复 `mesh3d::orbit` Z-up 相机 `up` 向量反向问题。
  - CLI：`INKFORGE_OUT=output ./target/debug/inkforge hull lifeboat_hull_loft`
  - MCP：`inkforge_hull`
- **布局与标注稳定性（`exporters::layout`）**：`obstacles()` 跳过 `LayerRole::Annotation` 容器，并锁定落在显式填充衬底/印章/牌匾内的文字，彻底消除 `"芝麻开门"`、朱砂印章 `"墨/奇"` 与暗色标题栏被推飞的排版穿模。
- **素描 / 风格化矢量 IR 实测验证**：在**零降级、100% 可编辑 SVG/DXF** 下支持结构素描（三大面五调子、顺肌理排线、微抖动出头、纸纹底噪）、简笔画、水墨写意（宣纸晕染、留白云气、严格边界内斧劈皴、朱砂印章）、油画风格化（冷暖撞色 + 区域内刮刀色块近似）。
- **边界说明**：连续石墨揉抹、真实纸纤维、真实油彩物理凹凸与照片级微纹理不属于程序化矢量 IR，必须挂载标记 `ModelGuess` 的 `RasterLayer`，不进 `STEP`/`DXF`、可一键剥离。

## 三大核心测试题（已精简固定）

所有历史旧测试已归档至 `examples/archive/`；主测试集仅保留以下三道（保留 `display-list-demo.json` / `provider-batch.json` / `ink-sample.json` 供单元测试夹具使用）：

| 测试题 | 文件 / 命令 | 对象 / DXF | 960×640 像素差 | 480×320 像素差 | WCAG 最低 | Hard Gates |
|---|---|---:|---:|---:|---:|---|
| ① 救生艇（结构总图） | `examples/test-lifeboat.jsonl` | 274 / 1824 | `0.00101` | `0.00150` | `5.73` / `4.66` | **PASS** |
| ① 救生艇（钢笔素描） | `examples/test-lifeboat-sketch.jsonl` | 431 / 1490 | `0.00000` | `0.00000` | `9.06` / `8.40` | **PASS** |
| ① 救生艇（3D 放样） | `inkforge hull lifeboat_hull_loft` | V=546 / F=1088 / χ=2 | — | — | — | **watertight, STEP Pass (`2.70e-9`)** |
| ② 毛驴（钢笔素描） | `examples/test-donkey-sketch.jsonl` | 275 / 4756 | `0.00014` | `0.00038` | `8.62` / `8.64` | **PASS** |
| ③ 阿里巴巴（简笔画） | `examples/test-alibaba-line.jsonl` | 70 / 2498 | `0.00061` | `0.00122` | `7.45` / `7.45` | **PASS** |
| ③ 阿里巴巴（钢笔素描） | `examples/test-alibaba-sketch.jsonl` | 119 / 2647 | `0.00032` | `0.00046` | `9.04` / `8.88` | **PASS** |
| ③ 阿里巴巴（水墨写意） | `examples/test-alibaba-ink.jsonl` | 107 / 2699 | `0.00028` | `0.00051` | `7.76` / `7.76` | **PASS** |
| ③ 阿里巴巴（油画风格） | `examples/test-alibaba-oil.jsonl` | 203 / 10861 | `0.00032` | `0.00053` | `13.76` / `13.76` | **PASS** |

## 工作区结构

- `crates/ink-core`：Ink 笔迹真源、`Document` / `LayerRole` / `RenderPurpose` / `Paint` / `CubicPath`
- `crates/commands`：原子命令批次、契约校验、版本锁、`override_slot`
- `crates/motifs`：参数化语义模板（三次贝塞尔船体/救生圈/球冠/毛驴等）
- `crates/exporters`：单一指令流 `ir.rs`（`DisplayOp` → SVG/DXF）、`gates.rs`（6 项 Hard Gates）、`layout.rs`（避让 + 牌匾锁定）、`drawing.rs`（GB/T 第一角法工程四视图）
- `crates/render`：`tiny-skia =0.11.4`、`resvg` 同源闭环校验、`tests/golden.rs` 黄金回归测试
- `crates/mesh3d`：挤出、`csg`、**`loft` 水密双壳 3D 放样船壳**、`step` AP203 写出与回读、`audit`、`orbit`
- `crates/app`：CLI（`validate` / `sketch` / `displaylist` / **`hull`** / `render` / `serve`）与 MCP stdio 服务（含 **`inkforge_hull`**）
- `docs/`：渲染后端方案、Canvas 定位、测试图质量收口报告
- `output/`：最新验证渲染图、`lifeboat_hull_loft.{step,stl,obj}` 与离线交互查看器 `lifeboat_3d_viewer.html`

## 快速运行

```bash
# 全量测试（含 resvg 黄金回归与 mesh3d::loft 水密 STEP 回读）
cargo test --workspace
cargo test -p render --features resvg
cargo test -p inkforge --features full

# 编译并导出真 3D 放样船壳
cargo build -p inkforge --features full
INKFORGE_OUT=output ./target/debug/inkforge hull lifeboat_hull_loft

# 运行三大测试题（示例：救生艇结构总图）
INKFORGE_OUT=output ./target/debug/inkforge serve < examples/test-lifeboat.jsonl
```

## 文档导航

- [docs/测试图质量收口报告.md](docs/测试图质量收口报告.md)
- [docs/渲染后端方案.md](docs/渲染后端方案.md)
- [docs/Canvas能力与渲染后端定位.md](docs/Canvas能力与渲染后端定位.md)
