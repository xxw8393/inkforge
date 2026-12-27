# Canvas 能力与渲染后端定位

> 更新日期：2026-12-27（v0.5）

## 一、核心原则

Canvas 2D 是即时模式光栅化器，能力远不止 `moveTo/lineTo`，但它画完是像素，不是结构化状态。

正确分工是：**模型和画布只产结构化 `DisplayList IR`，内核做执行，IR 做契约，报告做证伪**。像素永不作为交付物。

## 二、v0.5 已打通全通道零降级

此前（v0.4）`displaylist::to_batch` 把 12 条贝塞尔近似成折线，把 16 个渐变、2 个图案、3 个合成、12 个阴影、1 个 clip 写进 `explanation` 了事，并丢弃了 2 个超视口背景矩形（`DowngradeReport` 总计 **59** 项降级）。

v0.5 已按四刀彻底打通：

1. **唯一指令流**：`Document + Theme + RenderPurpose` → `exporters::ir::build_display_list()` → `Vec<DisplayOp>`，同时驱动 `SVG (resvg)` / `tiny-skia` / `DXF` / `evidence`。
2. **`Paint` 全通道入 Scene 与双后端**：
   - `SceneObject.paint: Option<Paint>`（向后兼容，命令层可选字段）
   - 线性/径向渐变（含 `rgba(...)` 透明色标）→ SVG `<linearGradient>/<radialGradient>` & `tiny-skia` Shader
   - 图案（`hatch`/`dots`）→ SVG `<pattern>` & `tiny-skia` `Pattern`（`Bilinear` 采样）
   - 混合模式（`multiply`/`screen`/`overlay`）→ 外层独立 `<g style="mix-blend-mode:...">` & `tiny-skia` 离屏隔离层
   - 阴影 → SVG `feDropShadow`（`userSpaceOnUse`）& `tiny-skia` 三遍盒式模糊
   - 裁剪 → 按对象 `<clipPath>` & `tiny-skia` `Mask`
   - 超视口背景（天空/草地/远山）→ `Command::Viewport` 锁定 900×560 逻辑视口 + 按逻辑框裁剪保留，不再丢弃
3. **`CubicPath` 一等公民**：删除 `sample_smooth` 6 采样折线近似，`smooth:` 按 Catmull-Rom 精确公式（`tension=0.5`）转为 `M ... C ... [Z]`。
4. **Hard Gates 闭环**：`downgrade_total` 非零即 `consistent=false` 阻断交付。

## 三、实测对比（`examples/display-list-demo.json`）

| 指标 | v0.4（降级版） | v0.5（无损 IR 版） |
|---|---:|---:|
| `bezier_approximated` | 12 | **0** |
| `gradient` | 16 | **0** |
| `pattern` | 2 | **0** |
| `composite` | 3 | **0** |
| `shadow` | 12 | **0** |
| `clip` | 1 | **0** |
| `closed_fill` | 11 | **0** |
| `background` | 2 | **0** |
| `total` / `lossless` | 59 / `false` | **0 / `true`** |
| `tiny-skia` vs `resvg`（900×640） | 仅线框 | **`0.00000`** |
| `tiny-skia` vs `resvg`（450×320） | — | **`0.00010`** |
| `dxf_lines` | — | **890** |
| `traceability_ok` | — | **`true`** |
| 900×640 Hard Gates | — | **PASS**（WCAG `4.59`） |
| 450×320 Hard Gates | — | **拦截**（页脚深色字压草地，WCAG `4.46 < 4.5`） |

对应效果图：`output/effect-displaylist.png`（`resvg` 含文字）与 `output/displaylist-scene.png`（`tiny-skia` 几何通道）已与 `output/canvas-capability-demo.png` 视觉对齐。

## 四、明确边界

- 以上无损仅针对**程序性矢量意图**（形状、曲线、配色、渐变、图案、层级、裁剪、合成、阴影、参数、约束）。
- 若模型请求“厚涂光影、毛发质感、照片级”，必须作为独立 `RasterLayer` 挂载在锁定骨架之上，标明 `Origin::ModelGuess`、不可编辑、不进 DXF/STEP、可一键剥离，绝不伪装成矢量无损。

## 五、复现

```bash
INKFORGE_OUT=output ./target/debug/inkforge displaylist examples/display-list-demo.json
INKFORGE_OUT=output ./target/debug/inkforge serve < examples/test-displaylist.jsonl
```
