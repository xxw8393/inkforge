# InkForge 技术设计文档

> **代码基线**：`inkforge-main.zip`（2026-12-28 快照，README 标注 v0.6.0）
> **文档性质**：基于源码静态分析整理的第一份系统设计说明书，描述"代码实际是什么、为什么这样设计、边界在哪里"
> **分析方式**：通读 13 个 crate 共约 10,600 行 Rust 源码、Cargo 配置、4 份既有文档、示例输入与 `output/` 实测报告；本环境无 Rust 工具链，未重新执行 `cargo test`，文中"实测数据"均引自仓库内已归档报告
> **维护约定**：本文件是架构与契约的规范源；专题报告是某一轮验证的证据，README 是入口。三者冲突时以代码为准，并回写本文件

---

## 1. 项目定位与设计原则

### 1.1 一句话定位

InkForge 是一个**可控 AI 辅助绘制引擎**：把粗糙手绘笔迹规整成精确几何，再让大模型以"程序（命令批次）"而非"像素"的方式逐步细化，最终从**同一份结构化指令流**一致地输出 SVG、光栅图、DXF 与 3D 实体。

```
手绘粗糙种子 → 零模型几何规整 → 大模型按程序逐步细化
            → 无损 DisplayList IR → 四路一致输出（Canvas / tiny-skia / resvg SVG / DXF）
            → 真 3D 放样 STEP / STL / OBJ
```

### 1.2 核心原则（贯穿全部设计）

| 原则 | 含义 | 落地位置 |
|---|---|---|
| **模型产程序，内核做执行** | LLM 只输出命令批次 JSON，绝不直接写场景状态或像素 | `providers::LlmProvider`、`commands::Executor` |
| **IR 做契约** | 所有交付后端只消费 `DisplayOp` 指令流，不再各自解读 `Document` | `exporters::ir` |
| **报告做证伪** | 任何降级、穿模、比例失衡、文字碰撞、对比度不足都显式拦截，不靠人眼猜 | `DowngradeReport`、`HardGateReport`、`SvgVerifyReport`、`VerifyReport` |
| **笔迹永不丢** | 原始 `Ink` 是唯一真源，撤销只回退结构化对象，不删笔迹 | `Document::ink` / `undo()` |
| **来源可证明** | 每个对象标记 `Geometric` / `UserSpecified` / `ModelGuess`，猜的不能伪装成算出来的 | `Origin`、`SceneObject`、`theme_color` |
| **离线优先、零核心依赖** | 13 个 crate 中仅 `render` 可选引入 `tiny-skia` / `resvg`；JSON、PNG、STEP 全部手写 | `Cargo.toml`、`commands::json`、`render::png`、`mesh3d::step` |
| **确定性优先** | 同输入同输出；同 seed 同意图同结果；两次渲染逐像素一致 | `determinism_check`、`LocalGenProvider`、`LocalProvider` |

### 1.3 明确的能力边界

- **可无损进 IR**：形状、三次贝塞尔、配色、渐变、图案、层级、裁剪、混合、阴影、参数与约束。
- **不可伪装成矢量**：连续石墨揉抹、真实纸纤维、油彩物理凹凸、照片级微纹理。规范要求挂 `RasterLayer` 并标记 `Origin::ModelGuess`，不进 STEP/DXF、可一键剥离。**当前代码尚无 `RasterLayer` 类型**，该约束由 Prompt 与文档约定，未由类型系统强制（见 §14）。
- **STEP**：手写轻量 AP203 解析平面 B-rep，不声称覆盖 AP242/PMI。
- **中文 OCR**：`recognizers::chinese` 是笔画方向直方图 + 模板匹配的骨架，不是通用中文 OCR。
- **JSON**：`commands::json` 是极简子集解析器，只服务命令批次与小载荷元数据。

---

## 2. 总体架构

### 2.1 分层视图

```mermaid
flowchart TB
  subgraph IN[输入层]
    HTML[canvas.rs 自包含 HTML 画布<br/>Pointer Events 采点]
    INK[Ink JSON<br/>strokes + t + pressure]
    IRJSON[DisplayList IR JSON<br/>items + viewport + fit]
    BATCH[命令批次 JSON<br/>大模型 / MCP / 文件]
  end

  subgraph CORE[内核层：纯标准库]
    IC[ink-core<br/>Document / Element / Paint / BBox / Origin]
    CMD[commands<br/>词汇表 + 契约校验 + 原子执行]
    GS[geom-snap / grouping<br/>零模型热路径]
    REC[recognizers<br/>Router / $1 / 中文模板]
    MOT[motifs<br/>参数化语义模板]
    PROV[providers<br/>LlmProvider / critic / prompts]
    EV[evidence<br/>软件光栅 / measure / diff]
    KER[kernels<br/>表达式 / 约束求解 / 特征树]
    M3[mesh3d<br/>挤出 / CSG / loft / STEP / audit]
  end

  subgraph CONTRACT[契约层]
    EXP[exporters::ir<br/>build_display_list → Vec&lt;DisplayOp&gt;]
    LAY[exporters::layout<br/>文字避让]
    GATE[exporters::gates<br/>6 项 Hard Gates]
    DRW[exporters::drawing<br/>GB/T 第一角法工程图]
  end

  subgraph OUT[输出层]
    SVG[分层 SVG]
    SKIA[tiny-skia RGBA]
    RESVG[resvg 复核]
    DXF[DXF R12]
    PNG[std-png / evidence 预览]
    STEP[STEP AP203 / STL / OBJ / orbit]
  end

  subgraph APP[应用层]
    CLI[inkforge CLI]
    MCP[serve: MCP stdio JSON-RPC]
  end

  HTML --> INK --> GS --> REC --> CMD
  IRJSON -->|displaylist::to_batch 无损转换| CMD
  BATCH --> CMD
  CMD --> IC
  IC --> EXP
  MOT --> EXP
  LAY --> EXP
  EXP --> SVG --> RESVG
  EXP --> SKIA
  EXP --> DXF
  IC -.旁路直读.-> EV --> PNG
  IC -.旁路直读.-> DRW
  IC -.旁路直读.-> GATE
  EXP --> GATE
  IC --> KER --> M3 --> STEP
  PROV --> BATCH
  CLI --> CMD
  MCP --> CMD
```

### 2.2 Workspace 与依赖拓扑

根 `Cargo.toml`：`resolver = "2"`，`edition = "2021"`，`version = "0.1.0"`，`license = "MIT OR Apache-2.0"`，`[profile.release] opt-level = 3, lto = true`。共 13 个 member crate。

依赖是严格的单向无环分层（`Cargo.toml` 可验证）：

```
ink-core（零依赖，唯一真源）
  ├── motifs（零依赖）
  ├── geom-snap / grouping / kernels / commands
  │     └── recognizers（geom-snap + grouping）
  │           └── providers（commands）
  ├── evidence（motifs）
  │     ├── mesh3d
  │     └── render（+ exporters + motifs）
  └── exporters（motifs）
        └── app/inkforge（全部 crate）
```

**关键约束**：`ink-core` 不依赖任何 crate（含工作区内 crate），确保数据模型不会被上层实现污染；`providers` 不依赖 `ink-core` / `exporters`，只通过 `commands` 与字符串摘要交互，保证模型插件与内核解耦。

### 2.3 Crate 职责一览

| Crate | 行数级 | 职责 | 关键公开项 |
|---|---:|---|---|
| `ink-core` | 683 | 唯一真源与唯一产物：笔迹、文档、图元、样式、修订快照 | `Document`、`SceneObject`、`Element`、`Paint`、`LayerRole`、`RenderPurpose`、`Origin`、`parse_cubic_path`、`text_width` |
| `commands` | 861 | 命令词汇表、契约校验、原子批次执行、极简 JSON | `Batch`、`Command`、`Executor`、`ContractError`、`json::J` |
| `geom-snap` | 414 | 零模型热路径：重采样、DP 简化、线/圆拟合、直角吸附、端点 joining | `SnapOptions`、`classify`、`FitResult`、`join_endpoints` |
| `grouping` | 110 | 停顿分组（1.1s）、文字分行、闭合度 | `group_bursts`、`group_lines`、`closure_ratio` |
| `recognizers` | 553 | 三域路由 + $1 单笔手势 + 中文模板匹配 | `Router`、`Recognizer`、`GestureRecognizer`、`ChineseRecognizer` |
| `motifs` | 508 | label → 参数化矢量模板（贝塞尔船体、救生圈、球冠、毛驴等） | `motif`、`Frame`、`Part`、`Shape`、`is_contain_label` |
| `providers` | 735 | 大模型插件、降级、局部生成、critic 循环、固化 Prompt | `LlmProvider`、`CurlProvider`、`LocalGenProvider`、`run_loop`、`PROMPT_VERSION` |
| `evidence` | 371 | 软件光栅化、量化 measure、diff 热力图、修订版证据绑定 | `Raster`、`rasterize`、`measure`、`diff_heatmap`、`EvidenceStore` |
| `kernels` | 576 | 参数表达式、2D 约束求解、特征树依赖重算 | `expr::eval`、`solver::solve`、`FeatureTree` |
| `mesh3d` | 1102 | 挤出、凸半空间 CSG、水密双壳放样、STEP 写出/回读、几何审计、orbit | `Mesh`、`CsgSolid`、`loft_hull_mesh`、`topology_check`、`to_step`、`verify_roundtrip` |
| `exporters` | 1600 | DisplayList IR 唯一指令流、Hard Gates、文字避让、工程四视图、SVG/DXF/scene JSON | `ir::build_display_list`、`ir::svg_from_ir`、`ir::dxf_from_ir`、`gates::evaluate_gates`、`layout::place_texts`、`drawing::drawing_svg` |
| `render` | 1007 | 可插拔后端、纯标准库 PNG、tiny-skia IR 光栅、resvg 四路闭环、icosphere | `Renderer`、`RenderOptions`、`skia::render_ir_rgba`、`resvg::verify_roundtrip_with_downgrade` |
| `app/inkforge` | 1440 | CLI、HTML 画布、DisplayList→Batch 转换、MCP stdio 服务、demo/pipeline/deliver/repl | `main`、`serve::run`、`displaylist::to_batch`、`canvas::HTML` |

### 2.4 构建矩阵与依赖锁定

| 层 | Feature | 引入内容 |
|---|---|---|
| `render` | 默认 | 无外部 crate，`StdRenderer` → `evidence::rasterize` → 手写 PNG |
| `render` | `skia` | `dep:tiny-skia` =0.11.4（`std` / `simd` / `png-format`） |
| `render` | `resvg` | `dep:resvg` 0.45（`text` / `system-fonts`），**且隐含 `skia`** |
| `inkforge` | 默认 | 无 |
| `inkforge` | `skia` / `resvg` / `full` | 透传至 `render`，`full = skia + resvg` |

**同源决策**：`tiny-skia` 锁为精确 `=0.11.4`，与 `resvg 0.45` 内部依赖同版，使"tiny-skia 直接光栅化 IR"与"SVG 经 resvg 光栅化"两条路径共享同一套光栅化内核，像素级比对才有意义。`Cargo.lock` 中其余间接依赖（`fontdb`、`rustybuzz`、`usvg`、`png`、`flate2` 等）均来自这两条可选链；默认构建完全离线可复现。`resvg` 的字体库通过 `OnceLock<Arc<fontdb::Database>>` 全局缓存。

---

## 3. 核心数据模型（`ink-core`）

### 3.1 真源与产物

```mermaid
classDiagram
  class Document {
    +HashMap~Id,Stroke~ ink
    +HashMap~Id,SceneObject~ objects
    +Vec~String~ layers
    +HashMap~String,LayerRole~ layer_roles
    +Vec~String~ hidden_layers
    +HashMap~String,BBox~ regions
    +Option~BBox~ viewport
    +ParameterTable parameters
    +u64 revision
    +Vec~DocumentSnapshot~ history
    +Vec~AuditRecord~ audit
    +Id next_id
    +visible_objects(purpose)
    +snapshot() / restore()
    +commit() / undo()
    +role_of(layer)
  }
  class SceneObject {
    +Id id
    +Element element
    +Vec~Id~ source_strokes
    +Origin origin
    +f32 confidence
    +bool locked
    +String layer / explanation
    +Option~Paint~ paint
    +i32 z_order
    +Vec~Id~ supersedes
    +HashMap~String,Element~ slot_overrides
  }
  Document "1" *-- "n" SceneObject
```

- `Point { x, y, t(ms), pressure }`：时间戳与压感是强信号，不丢；用于笔画分组、笔锋与抖动判定。
- `Stroke { id, points, tool }`，`Tool = Pen | Finger | Eraser`。
- `BBox` 提供 `union / width / height / diag / center`，是视口、区域蒙版、碰撞、布局、IoU 的统一几何单位。
- `Element` 9 种：`Line`、`Rect`（4 角）、`Ellipse`（半轴+旋转）、`Triangle`、`Polyline`、`CubicPath { d, closed }`、`Text`、`SemanticInstance { label, bbox, locked }`。**三次贝塞尔是一等公民**，路径以 SVG 子集 `M/L/C/Z` 字符串承载。
- `Paint` 全绘制通道：`fill / fill_opacity / gradient / pattern / stroke / stroke_width / stroke_dash / composite / shadow / clip`。`Gradient` 支持 `Linear{from,to,stops}` 与 `Radial{center,radius,stops}`，`ColorStop { offset, color }`；`PatternKind = Hatch | Dots`；`BlendMode = SourceOver | Multiply | Screen | Overlay`。

### 3.2 可见性与排序（唯一过滤入口）

`visible_objects(purpose)` 是所有后端必须吃的排序后列表：

- `RenderPurpose`：`Draft`（编辑态，含 Seed 半透明）、`Diagnostic`（审计态，全显 + 来源色）、`Delivery`（成品态，剔除隐藏层、Seed、Guide 与被 `supersedes` 取代的旧对象）。
- `LayerRole::z_base()`：Seed −100 / Background 0 / Foreground 100 / Annotation 200 / Guide 300。
- 排序键：`(role.z_base(), layer 索引, z_order, id)`，保证跨后端层级顺序完全一致。
- `role_of(layer)`：优先显式 `layer_roles`，其次隐藏层推断为 Seed，再按名称映射（`bg/背景`、`标注`、`辅助` 等）。

### 3.3 原子提交与可追溯

```
Executor::validate(doc, batch)  → 在 doc.clone() 的临时副本上跑 run(dry=true)
Executor::apply(doc, batch)     → 再次 validate → snapshot() → run(dry=false) → commit()
                                  失败则 restore(&before)，revision 与审计均不变
Document::commit                → history.push(before); revision += 1; audit.push(...)
Document::undo                  → history.pop() → restore，ink 永不删除
```

一个原子批次 = 一个撤销条目。契约层显式保证：幂等 `request_id`（审计去重）、`revision` 严格锁、单批 ≤ 256 条命令（Prompt 推荐 ≤ 80）、锁定对象除解锁外一律拒绝、隐藏参考层只读、局部生成对象 bbox 必须落在 `regions` 蒙版内。

### 3.4 零依赖公共算法

| 函数 | 作用 |
|---|---|
| `parse_css_color` / `color_to_hex_alpha` | 解析 `#rgb` / `#rrggbb` / `#rrggbbaa` / `rgb()` / `rgba()` → RGBA8；SVG 导出统一取色 |
| `catmull_rom_to_cubic_d(pts, tension=0.5, closed)` | Catmull-Rom → `M ... C ... [Z]`，与画布 `smooth()` 数学同构，杜绝折线近似 |
| `parse_cubic_path` / `flatten_path_cmds` | `M/L/C/Z`（大小写、逗号兼容）↔ `PathCmd`；展平仅供 DXF / 软件光栅使用，**不改 IR 真源** |
| `transform_path_d` | 路径平移 + 等比缩放（供 `ObjectAction::Transform`） |
| `text_width(content, size)` | 统一文本度量：CJK 全角 1.0em、大写/数字 0.62em、其余 ASCII 0.48em、空白 0.28em、其他 0.85em；bbox / 视口 / 布局 / 避让共用，杜绝四处各写各的 |

---

## 4. 命令与执行契约（`commands`）

### 4.1 批次结构

```json
{
  "request_id": "唯一字符串",
  "revision": 3,
  "commands": [ { "op": "...", ... } ]
}
```

`Batch::from_json` 用自研 `json::J`（`Null/Bool/Num/Str/Arr/Obj`，对象为 `Vec<(String,J)>` 线性查找）解析，再逐条 `command()` 转成强类型 `Command`。

### 4.2 命令词汇表

| op | 载荷 | 语义 |
|---|---|---|
| `add_object` | `shape` + 形状字段 + `layer / region / origin / confidence / explanation / locked / paint / z_order / supersedes` | 追加结构化对象；支持顶层 `clip:[x0,y0,x1,y1]` 语法糖 |
| `viewport` | `bbox` | 锁定显式逻辑视口（如 900×560），优先于自动包围盒 |
| `region` | `action: add\|delete`、`name`、`bbox` | 局部生成蒙版注册/注销 |
| `replace_region` | `region`、`layer` | 只清 `explanation` 以「程序化局部生成」开头的图元，用户/种子图元不动；与后续插入同批 = 一个 undo 步 |
| `object` | `id` + `action` | `transform / update / duplicate / delete / lock / rename / override_slot / set_paint` |
| `param` | `name / value / min / max / unit` | 带单位与范围的参数表入口 |
| `layer` | `action: add\|rename\|delete\|hide\|show` | `add` 可带 `role`；`default` 层不可删；非空层不可删 |

`override_slot` 是细化的关键：把语义模板的**命名槽位**（如 `hull.sheer_curve`）替换成新 `Element`，而不是叠画一条新折线；槽位存在 `SceneObject::slot_overrides`，在 `build_display_list` 时生效。

### 4.3 契约错误

`ContractError`：`EmptyBatch`、`TooManyCommands`、`DuplicateRequest`、`StaleRevision{expected,got}`、`UnknownLayer`、`UnknownObject`、`ObjectLocked`、`BadRange`、`NonFinite`、`Parse`、`AlreadyExists`、`UnknownRegion`、`OutsideRegion`。

设计要点：**校验在临时副本上跑完整执行**（而非静态检查），因此"第 200 条命令违反区域约束"也会整批拒绝，不会出现半提交状态。`check_finite` 拦截 NaN/Inf 与非法置信度；`Param` 校验值域与单位长度 ≤16。

---

## 5. 输入与识别管线

### 5.1 HTML 画布的双导出（`app/src/canvas.rs`）

自包含单文件 HTML，零 CDN 依赖，Pointer Events 采 `t / pressure / tilt / coalesced`：

- **输入层**：导出 `ink.json`（`{"strokes":[{id, tool, points:[{x,y,t,pressure}]}]}`）→ `inkforge sketch` 走零模型热路径。
- **预览层**：Canvas 2D 即时预览（贝塞尔、压感变宽、渐变、图案、clip、composite、shadow、Path2D、文字度量、离屏合成），每次绘制**同步产出结构化 IR 指令**，导出 `display-list.json`。
- IR JSON 结构：`{version:"0.4", source:"canvas-2d", viewport:[0,0,VW,VH], fit:"contain", items:[...]}`，单条 item 含 `id / layer / role / origin / confidence / locked / b / paint / shape / clip`。`shape.type` 支持 `rect / ellipse / poly / path / cubic_path / text / region`；`path.d` 支持 `smooth:`（Catmull-Rom）与 `poly:` 前缀。
- 内置"演示板"生成器铺出覆盖渐变、图案、合成、阴影、裁剪、超视口背景的 IR 指令；`examples/display-list-demo.json` 是其归档夹具（`version 0.4`、21 条 item：12 path / 2 rect / 2 poly / 2 ellipse / 2 text / 1 region）。

### 5.2 Ink → 结构图元热路径

```
Ink JSON / seed_strokes
  → grouping::group_bursts(idle_ms=1100) 停顿成笔画组
  → recognizers::Router::route(strokes)
      ├─ ShapeRecognizer → geom-snap::classify
      ├─ TextRecognizer → gesture($1) / chinese 模板
      └─ EngineeringRecognizer → SnapOptions 更严格的规整
  → Vec<Candidate<Element>> + escalate 标志
  → cmd_for_element → Batch → Executor::apply
  → 回填 source_strokes（可证明性）
```

`geom-snap::SnapOptions` 集中全部阈值，便于固定测试集验收：

| 参数 | 默认 | 含义 |
|---|---:|---|
| `ortho_deg` | 8.0 | 水平/垂直吸附容差 |
| `right_deg` | 12.0 | 直角容差 |
| `corner_ratio` | 0.015 | DP 简化容差 = 包围盒对角 × 比例 |
| `closed_gap_ratio` | 0.18 | 首尾间隙 < 路径长 × 比例视为闭合 |
| `line_deviation_ratio` | 0.035 | 直线拟合偏差 |
| `circle_rms_ratio` | 0.07 | rms/r 阈值 |
| `join_ratio` | 0.06 | 端点吸附 = 草图对角 × 比例 |
| `min_screen_size` | 25.0 | 最小可规整尺寸 |
| `RESAMPLE_N` | 64 | 按弧长均匀重采样点数 |

`FitResult { element, confidence, explanation, residual }`：置信度由拟合误差推出，不是模型概率；`residual > ESCALATE_RESIDUAL(0.8)` 或 `confidence < ESCALATE_CONFIDENCE(0.35)` 才允许升级冷路径（模型/语义层）。`join_endpoints` 吸附共端点，`square_angle` 做直角规整。

### 5.3 识别器的诚实边界

- `gesture.rs`：完整 $1 Unistroke（centroid → resample → indicative angle → rotate → scale → translate → 模板匹配），可 `train`，只认单笔手势。
- `chinese.rs`：笔画方向直方图 + 结构特征模板匹配，内置一组结构简单常用字，支持 `train`，明确不是通用 OCR。
- `Router` 三域 `Text / Shape / Engineering` 共用 `Recognizer` trait 与 `Candidate<T>{value, confidence, origin, explanation}`；概率引擎不常驻绘制路径。

### 5.4 语义模板（`motifs`）

`motif(label, &Frame) -> Vec<Part>` 把 `SemanticInstance` 从"虚线占位框"变成真实可绘制图元，坐标归一化到 0..1 再按 bbox 缩放。关键词命中：船体/船壳/舷弧/救生艇/船、救生圈/圆环、兔子/乌龟、山洞/芝麻/洞口/拱门、油罐/大盗/坛、毛驴/donkey、球冠/球面/球体、人/阿里巴巴/主角；未命中退回虚线包围框。

`Part { shape, style, slot }`，`Style = Outline | SoftFill | Dashed`。`is_contain_label()` 标记需等比缩放的语义体，供 Hard Gate 做畸变检测。`to_segments()` 把模板展平为线段供避让与证据光栅使用。**exporters / evidence / render 共用同一份 motif**，是"所见即所得"的前提。

---

## 6. DisplayList IR：系统的核心契约

### 6.1 为什么需要它

v0.4 之前 `exporters::svg`、`render::skia`、`evidence` 各自解读 `Document`，产生"改了 A 漏了 B"的漂移：`displaylist::to_batch` 曾把 12 条贝塞尔近似成折线、把渐变/图案/合成/阴影/clip 写进 `explanation` 了事、丢弃 2 个超视口背景矩形，`DowngradeReport` 合计 59 项降级。v0.5 起以**唯一指令流**收口：所有交付后端只消费 `&[DisplayOp]`。

### 6.2 构建流程

```mermaid
flowchart LR
  DOC[Document] --> VIS[visible_objects(purpose)<br/>统一过滤与排序]
  THEME[Theme<br/>Delivery / Diagnostic] --> COLOR[theme_color / origin_hex<br/>唯一色表]
  LAYOUT[layout::place_texts<br/>文字避让 + 牌匾锁定] --> IR
  MOTIF[motifs::motif + slot_overrides] --> IR
  VIS --> IR[build_display_list<br/>→ Vec&lt;DisplayOp&gt;]
  COLOR --> IR
  IR --> VP[compute_viewport / fit<br/>显式视口优先，等比 letterbox]
  IR --> CHECK[verify_traceability<br/>id / layer / revision 反查]
  IR --> SVG[svg_from_ir]
  IR --> SKIA[skia::render_ir_rgba]
  IR --> DXF[dxf_from_ir]
  IR --> GATES[evaluate_gates]
  SVG --> RESVG[resvg 复核光栅]
  RESVG --> CMP[verify_roundtrip_with_downgrade<br/>像素差 < 0.005]
  SKIA --> CMP
  DXF --> CMP
  GATES --> CMP
```

`build_display_list(doc, theme, purpose, include_text)`：

1. 调 `layout::place_texts(doc)` 得到 `id → Placement{x,y,leader}`；
2. 走 `doc.visible_objects(purpose)` 拿唯一排序列表；
3. 每个对象按 `(role.z_base(), layer_idx, z_order, id)` 计算 `z`；
4. `SemanticInstance` → 展开 `motif()`，对每个 `Part` 检查 `slot_overrides[slot]` 决定是否替换；
5. `Text` → 取避让后的坐标，必要时生成 `leader_from` 引线；
6. 其余 `Element` → `element_to_ir_shape` 一一映射（无降级）；
7. 元数据（`id / layer / role / z / origin / confidence / revision / explanation / label`）随每条 op 携带。

### 6.3 IR 数据结构

```rust
pub enum IrShape {
    Line { from, to },
    Poly { points },          // 开放折线
    Polygon { points },       // 闭合填充
    Ellipse { cx, cy, rx, ry, rot },
    Cubic { d: String, closed: bool },          // 一等公民，不展平
    Text { content, x, y, size, leader_from: Option<(f64,f64)> },
}

pub struct DisplayOp {
    pub id: Id, pub layer: String, pub role: LayerRole, pub z: i32,
    pub label: String, pub shape: IrShape, pub paint: Paint,
    pub clip: Option<BBox>, pub composite: BlendMode, pub shadow: f32,
    pub origin: Origin, pub confidence: f32, pub revision: u64,
    pub explanation: String,
}
```

`DisplayOp::bbox()` 统一计算包围盒（文字用 `text_width`），供视口、裁剪、阴影滤镜区域、文字碰撞、WCAG 采样复用。`Theme::Diagnostic` 使用 `origin_hex()`（Geometric 深灰 / ModelGuess 橙 / UserSpecified 绿），`Theme::Delivery` 使用 `theme_color()` 语义色表；诊断色绝不污染交付画面。

`compute_viewport` 优先 `doc.viewport`（显式锁定），否则从 IR 包围盒外扩 `pad`；`render::skia::fit(vp,w,h) -> (scale, tx, ty)` 提供统一 letterbox 尺度与居中偏移，SVG 与 tiny-skia 两路共用。

### 6.4 四路后端执行细节

| 后端 | 入口 | 消费方式 | 关键实现 |
|---|---|---|---|
| **分层 SVG** | `ir::svg_from_ir(ops, vp, include_text)` | 一对一序列化 `DisplayOp`，按层输出 `<g inkscape:groupmode="layer">`，每条带 `data-id/data-origin/data-confidence/data-revision/data-explanation` | `<defs>` 集中渐变/图案/clipPath/filter；文字含引线折线与圆点；`fill / gradient / pattern / stroke / dash` 分三次绘制避免阴影重复触发 |
| **tiny-skia** | `skia::render_ir_rgba(ops, vp, opts)` | 逐 op 构造 `PathBuilder`（Cubic 用 `cubic_to`） | `FillRule::Winding`、AA 开、`Stroke{width*s, Round cap/join, StrokeDash}`；`rect_mask` 做按对象裁剪；`Pattern::new(tile, Repeat, Bilinear, ...)` 16×16 tile；三遍可分离盒式模糊逼近阴影；非 SourceOver 时先画到离屏 `Pixmap` 再以目标 `BlendMode` 一次性合入 |
| **DXF R12** | `ir::dxf_from_ir(ops)` | 只消费几何通道 | `$ACADVER=AC1009`，按 layer 出 `LAYER` 表；`Line/Poly/Polygon` 直接出 `LINE`，`Ellipse` 64 段折线，`Cubic` 用 `flatten_path_cmds(cmds, 16)` 每段曲线 16 段展平；跳过 `Text` 与 Seed |
| **std-png / evidence** | `StdRenderer` → `evidence::rasterize` | **旁路：直接读 `Document`**（默认后端，零依赖确定性线框预览） | 手写 PNG（zlib stored 块 + CRC32 + Adler32）；不参与 IR 一致性比对 |

> **架构诚实性说明**：README 与 `docs/渲染后端方案.md` 宣称的"单一指令流"覆盖的是**交付主链路**（SVG / resvg / tiny-skia / DXF / verify）。`evidence::rasterize`、`exporters::drawing::first_profile/drawing_svg`、`exporters::layout::place_texts` 仍直接读 `Document`。这些属于审计/制图/布局旁路，输出不参与四路像素一致性闭环，但改动 `Document` 语义时需注意它们不在 IR 保护伞内（见 §14）。

### 6.5 三个同源/对齐决策

1. **版本锁定 + 等比 Fit**：`tiny-skia =0.11.4` 与 `resvg 0.45` 内部同版；`fit()` 单一尺度 + 居中偏移；`Command::Viewport` 锁定逻辑视口。
2. **复合特效隔离**：SVG 若把 `filter` 与 `mix-blend-mode` 挂同一 `<g>`，filter 隔离会使混合看不到背景。因此 `svg_from_ir` 强制外层 `<g style="mix-blend-mode:...">` 包内层 `<g clip-path=... filter=...>`；tiny-skia 对应离屏 `Pixmap` 先按 `SourceOver` 画完阴影/填充/图案/描边，再以目标混合模式一次性合入。
3. **阴影与图案数值约定**：`stdDeviation = shadow * 0.5`，颜色 `#0f172a`、透明度 `0.28`，SVG 用 `feDropShadow` 且 `filterUnits="userSpaceOnUse"` 防裁切；tiny-skia 用三遍盒式模糊。图案用 `FilterQuality::Bilinear` 采样 16×16 重复 tile，消除半分辨率下采样混叠（历史误差 `0.03322 → 0.00010`）。

### 6.6 无损声明闭环（`DowngradeReport`）

`app::displaylist::to_batch(ir_text) -> (batch_json, DowngradeReport)` 把画布 IR 转成命令批次：

| 字段 | 含义 |
|---|---|
| `bezier_approximated` / `gradient` / `pattern` / `composite` / `shadow` / `clip` / `closed_fill` / `background` / `unsupported_shape` | 九类降级计数 |
| `items` / `commands` / `notes` | IR 条数、生成命令数、说明 |
| `total()` / `is_lossless()` | 九项之和；非零即阻断交付 |

关键实现：`smooth:` 路径经 `catmull_rom_to_cubic_d` 精确转 `cubic_path`；`paint` 全通道原样透传；超视口铺底矩形/远山按 IR 逻辑视口**无损裁剪**保留（用 item 自身 `b` 或 `viewport` 作 clip，缺省 `viewport` 时回退 `[0,0,900,560]`），不再丢弃；显式视口、图层角色、区域注册放批次最前，整批一个 undo 步。当前 `examples/display-list-demo.json` 的实测结果为 `total = 0 / lossless = true`（`app/src/displaylist.rs` 单测断言）。

---

## 7. 输出与导出体系

### 7.1 2D 交付

| 产物 | 入口 | 说明 |
|---|---|---|
| 分层 SVG | `exporters::svg` / `svg_themed` / `svg_geometry` | 唯一路径 `Document → IR → SVG`；`svg_geometry` 仅省略 `<text>`/引线，供几何等价性复核 |
| DXF R12 | `exporters::dxf` | 唯一路径 `Document → IR(include_text=false) → DXF` |
| 场景 JSON | `exporters::scene_json` | 参数快照 + 图层/隐藏层/视口/区域 + 对象来源标记 + `source_strokes` + 完整审计链，可继续迭代 |
| PNG（默认） | `render::StdRenderer` | `evidence::rasterize` → `png::encode_rgb`，零外部 crate |
| PNG（高质量） | `render::skia::SkiaRenderer` / `resvg::encode_png` | 前者消费 IR，后者复核 SVG 文本 |
| 工程图 SVG | `exporters::drawing::drawing_svg` | 见 §7.2 |

### 7.2 GB/T 风格第一角法工程四视图（`drawing.rs`）

严格从 `Document` 可见几何读取（跳过图框/背景/标注/草稿层），`first_profile()` 优先取零件矩形/折线、其次前景语义闭合轮廓，按面积择优。

- A4 横向等比画布（594 高），双层图框 + 分区刻度（GB/T 14689）。
- **统一比例**：长对正、高平齐、宽相等 + 45° 斜线辅助；FRONT (X×Z) 左上、TOP (X×Y) 正下、SIDE (Y×Z) 正右，另有 ISO 等轴测独立面板（顶面浅填、背面虚线消隐）。
- 标注：延伸界线（gap + overshoot）、正确朝向实心箭头（`arrow_h` / `arrow_v` 的 `dir` 显式定义）、白底避让文字、中心点划线、最接近工程标准比例字样。
- 标题栏：右下角，图名 + 第一角法圆锥台/双圆投影符号 + 单位/比例/修订/制图。
- 字体栈 `Noto Sans CJK SC, WenQuanYi Micro Hei, PingFang SC, sans-serif`。

### 7.3 3D 交付（`mesh3d`）

| 路径 | 产物 | 校验 |
|---|---|---|
| `extrude(profile, depth)` → 闭合 2D 轮廓单轴拉伸 | `stl_ascii` / `obj` / `orbit` 软件光栅 | `Mesh::signed_volume` |
| `csg::CsgSolid`（凸半空间布尔 + 凸分解） | `to_brep` → `step::to_step` / `to_stl` | `audit::audit` 蒙特卡洛独立真值，Fail 即阻断交付 |
| `loft::loft_hull_mesh(HullSpec)` 水密双壳放样 | STEP / STL / OBJ / 三向 orbit PPM | `topology_check` + `verify_roundtrip` |

`loft` 默认参数（单位 mm，对应玩具救生艇工程总图 `IF-LB-001`）：`length=380, beam=148, depth=128, thickness=8, stations=20, profile_samples=12`。由 `sheer_z(u)` 舷弧、`keel_z(u)` 龙骨、`half_beam(u)` 半宽、`hull_point(u, s, wall_inset)` U 型横剖面共同放样，`u_max=0.985` 收尾避免零面积退化三角形与非流形奇点。

`topology_check` 的 `watertight` 判据（五项全满足）：`boundary_edges == 0`、`non_manifold_edges == 0`、每条无向边恰有一正一反两次有向引用（`dir_ok`）、欧拉示性数 `χ = V − E + F == 2`、有向体积 > 0。README 实测：`V=546, E=1632, F=1088, χ=2`。

`step::to_step` 手写 AP203 解析平面 B-rep；`verify_roundtrip` 顺着 `ADVANCED_FACE → FACE_BOUND → EDGE_LOOP → ORIENTED_EDGE → EDGE_CURVE → VERTEX_POINT → CARTESIAN_POINT` 重建面环，用散度定理重算体积，核对**面数、闭合壳数、实体数、读回体积、相对误差（阈值 `1e-6`）** 五项；任一不符返回 `VerifyStatus::Fail`。放样船壳实测 `rel_err=2.70e-9`。

`audit::audit` 用与 B-rep 构造路径完全解耦的**半空间平面集蒙特卡洛采样**作独立真值，与散度定理体积比对；`Verdict::Fail` 由 `inkforge_csg` 直接阻断 STEP/STL 交付。

---

## 8. 布局、门禁与一致性闭环

### 8.1 文字避让（`layout.rs`）

`place_texts(doc) -> HashMap<Id, Placement>`，零依赖、亚毫秒级：

1. `obstacles()` 收集非文字可见图元的包围盒，**跳过 Background / Seed / Guide / Annotation 层**（Annotation 容器不作为障碍，避免标注层背景框把文字推飞）。
2. 收集 Annotation 层上**显式填充**的衬底/印章/牌匾 `plaques`；落在其中的文字锁定原位，绝不移动。
3. 文字按字号降序优先占位（标题/主公式先站好）。
4. 候选槽位：原位 + 8 方向 × 3 档非零距离（`gap = size × 1.3`，倍率 1.0 / 1.8 / 2.6）；打分 = 文字重叠 `1000×`、几何轮廓重叠 `400×`、出界 `+20`、位移 `+5×k`、换方向 `+2×di`；`k ≥ 1.8` 时标记 `leader=true` 由 `svg_from_ir` 画引线。
5. 边界取 `doc.viewport` 或所有可见元素包围盒，含 40/60 单位容差。

### 8.2 六项 Hard Gates（`gates::evaluate_gates`）

| # | 门禁 | 阈值 | 实现 |
|---|---|---|---|
| 1 | 降级总数 | `downgrade_total == 0` | 由 `DowngradeReport::total()` 传入 |
| 2 | Seed/Guide 泄漏 | `seed_leak_count == 0` | 扫描交付 IR 中的 `role` |
| 3 | 文字碰撞 | `text_collision_count == 0` | 文字 bbox 两两相交面积 > 1.0 |
| 4 | 同类重复叠加 | `duplicate_iou_count == 0` | 同层同 `kind`/`label` 的 bbox IoU > 0.65 |
| 5 | 语义图元等比畸变 | `aspect_distortion_max ≤ 1.01` | 与 100×100 正方参考帧内同一 motif 的椭圆 rx/ry 缩放比之比 |
| 6 | WCAG 对比度 | `wcag_contrast_min ≥ 4.5` | WCAG 相对亮度公式；有几何层 RGBA 时在文字 bbox 内按 0.15/0.5/0.85 × 0.2/0.5/0.8 共 9 点采样背景，否则白底 |

`HardGateReport::score()` 误差分（0 = 完美，供 `critic::run_loop` 使用）：降级 ×10、Seed 泄漏 ×10、文字碰撞 ×2、重复 IoU ×3、畸变超限 ×5×超出量、对比度不足 ×1×缺口。`to_json()` 输出全部指标与 `failures[]`。任一失败即 `all_pass=false` 阻断交付。

### 8.3 四路一致性闭环（`render::resvg::verify_roundtrip_with_downgrade`）

```
geom_ops = IR(Delivery, include_text=false)
full_ops = IR(Delivery, include_text=true)
  ├─ verify_traceability(full_ops)           → traceability_ok
  ├─ svg_from_ir(geom_ops) → resvg 光栅      → svg_rgba
  ├─ skia::render_ir_rgba(geom_ops)         → ref_rgba
  ├─ 逐像素：三通道最大差 > 12 记坏点        → mismatch_ratio < 0.005
  ├─ svg_from_ir(full_ops, text=true) 可解析  → text_parsed
  ├─ dxf_from_ir(geom_ops) 数 "LINE"        → dxf_lines
  └─ evaluate_gates(full_ops, ref_rgba作背景) → gates.all_pass

consistent = mismatch_ratio < 0.005 && text_parsed && traceability_ok
          && downgrade_total == 0 && gates.all_pass
```

`render::determinism_check` 另做同场景同后端两次渲染逐字节一致检查。`render/tests/golden.rs` 锁死该闭环与 `override_slot` 回归（需 `--features resvg`）。

---

## 9. AI / 模型集成层

### 9.1 Provider 插件矩阵

```rust
pub trait LlmProvider {
    fn name(&self) -> &str;
    fn plan(&self, intent: &str, state: &str) -> Result<String, ProviderError>;  // 命令批次 JSON 文本
    fn critique(&self, evidence: &str, intent: &str) -> Result<String, ProviderError> { ... }
}
```

| 实现 | 行为 | 是否联网 |
|---|---|---|
| `CurlProvider` | OpenAI 兼容 `chat/completions`，`curl` 子进程桥接，`--max-time` 20s，key 从环境变量读不落盘，`strip_fence` 去模型 ```json 围栏 | 可选（默认 OpenAI URL，可配本地 Ollama） |
| `LocalProvider` | 按意图关键词（兔子/乌龟/大山/树林…）产确定性 `semantic_instance` 命令模板，同输入同输出 | 离线 |
| `FileProvider` | 从文件读外部 agent 产出的批次 | 离线 |
| `LocalGenProvider` | 区域蒙版内按 `seed=20261227` 程序化铺矢量山/树/云，输出仍走标准批次与 region 契约 | 离线 |
| `LocalCritic` | 读 measure 报告给可执行中文修正意图 | 离线 |
| `DeliveryProvider`（`flow.rs` 内） | 真实模型优先、失败回落 Local/LocalCritic 的组合 | 可选 |

`plan_with_fallback(primary, &LocalProvider, intent, state) -> (text, "provider" | "degraded-local" | "no-op")`：模型不在热路径，超时/失败永不阻塞绘制。`state_summary` / `state_summary_ex` 只给当前决策所需最小摘要（`revision / layers / objects / regions`），不传整张图。

### 9.2 交互循环

```
plan → apply → measure → critique → undo/keep（best-of）
```

`providers::critic::run_loop` 通过回调（`state_summary` / `apply` / `undo`）编排，不依赖 `Document`，契约边界干净；每轮记录 `Round{revision, program, score, critique, kept}`，误差分取 `MeasureReport::error + HardGateReport::score()`，变差即 `undo()`，达 `threshold` 或轮次上限终止，证据绑定到产生它的 revision。

### 9.3 版本化 Prompt 协议 `inkforge-ir-v1`

真源内嵌于 `providers/src/prompts.rs`，离线可导出（`inkforge prompt manifest|plan|critique|repair` 或 MCP `inkforge_prompt`），可审阅、可 diff、可回放。

- `PLAN_SYSTEM_PROMPT`：定义根结构与 7 类 op、8 种 shape、`paint` 全通道、溯源字段；明确"曲线一律三次贝塞尔，不要折线近似"、"细化优先 `override_slot`，严禁叠画"；写明专业性约束（接地、同尺度、遮挡、笔触裁剪、Annotation 衬底与 WCAG、RasterLayer 边界）与硬门禁（≤256 条、revision 锁、参考草稿放 seed/guide）。
- `CRITIQUE_SYSTEM_PROMPT`：按"降级/Seed 泄漏 → 比例/接地/遮挡 → 文字碰撞/WCAG → 局部构图"优先级输出 1~3 句中文可执行修正，不输出 JSON。
- `REPAIR_SYSTEM_PROMPT`：针对契约拒绝或 Hard Gate 失败输出最小 JSON 补丁批次，不重写已锁定对象。
- `build_plan_user_prompt` / `build_critique_user_prompt` 固定模板保证离线回放一致；`prompt_manifest_json()` 输出版本、offline_ready、三段 prompt 长度与输出契约。

### 9.4 环境变量

| 变量 | 默认 | 用途 |
|---|---|---|
| `INKFORGE_OUT` | `output` | 所有产物输出目录 |
| `INKFORGE_ENDPOINT` | `https://api.openai.com/v1/chat/completions` | OpenAI 兼容端点（设 `http://127.0.0.1:11434/v1/chat/completions` 可走本地 Ollama） |
| `INKFORGE_MODEL` | `gpt-4o-mini` | 模型名 |
| `INKFORGE_KEY_ENV` | `OPENAI_API_KEY` | 存放 key 的环境变量名（key 值本身不落盘） |

---

## 10. 参数化工程线（`kernels`）与证据闭环（`evidence`）

### 10.1 kernels

- `expr`：手写表达式解析（数字、变量、`+ - * /`、`min/max/sqrt/sin/cos/abs`），`Env::vars`、`eval`、`eval_table`（带单位与 min/max，返回求值表与错误表）。
- `solver`：阻尼 Gauss–Newton + 数值 Jacobian + 秩判定；`Constraint` 8 类（Coincident / Distance / Horizontal / Vertical / Parallel / Perpendicular / EqualLength / PointAt）；`SolveStatus` 可判 `Converged{dof}` / `UnderConstrained` / `OverConstrained` / `Failed`；`SolveReport{rms, iterations, residual_count, rank, dof}`。
- `tree`：`FeatureKind` 依赖图 + 参数化历史，`rebuild()` 只标记失效特征而保留其余模型；`extrude_depth()` 供 3D 挤出取深度。

### 10.2 evidence

- `rasterize(doc, vp, w, h)`：零依赖软件光栅，`origin_color` 按来源着色，按 `visible_objects` 顺序绘制。
- `measure(doc, vp, cur, reference, cols, rows)`：亮度 L1 误差、网格单元误差与"偏亮/偏暗/接近"提示、5bit 量化主色占比（≤12）、40 个确定性采样点、中线颜色分段扫描；`MeasureReport` 绑定 `revision`。
- `diff_heatmap`：亮度 0.3 / 色度 0.45 / Sobel 边缘 0.25 加权，97 百分位归一化，五级色带。
- `preview_svg`：带网格与坐标标注的人审预览；`EvidenceStore::record` 把证据与 revision 绑定，可 `for_revision` / `latest` 回看。
- `render::png::encode_rgb` 与 `write_ppm` 提供零依赖编码输出。

---

## 11. 接口参考

### 11.1 CLI（`inkforge`）

| 命令 | 作用 |
|---|---|
| `canvas` | 生成自包含 HTML 手绘画布到 `$INKFORGE_OUT/canvas.html` |
| `sketch FILE` | Ink JSON → 零模型规整 → 原子提交 → `sketch.svg` / `sketch-scene.json` |
| `gesture FILE` | $1 单笔手势识别，打印候选与分数 |
| `displaylist FILE` | Canvas DisplayList IR → 命令批次（含 `DowngradeReport`），写 `displaylist-batch.json` / `displaylist-scene.json` / `displaylist.svg` |
| `demo` | 端到端演示：种子 → 规整 → 原子提交 → Provider 细化 → 导出 + `demo-report.txt` |
| `validate` | 80 例固定测试集：召回率 / 规整度 / 误纠正率 / 热路径 p95 → `validation.json` |
| `pipeline` | P4 证据 → P5 约束/特征树 → P6 3D 挤出与 orbit → `pipeline-report.txt` |
| `deliver` | critic 循环 / STEP 往返 / 工程图 → `deliver-report.txt` |
| `repl` | CLI 交互画布：自然语言 → Provider → 契约 → 证据 → 人确认/撤销 |
| `run FILE` | 执行外部 provider 产出的命令批次 |
| `render [FILE] [W H]` | 渲染 PNG（默认零依赖后端 / `skia` 高质量），附确定性自检 |
| `hull [name]` | 水密双壳放样 → STEP/STL/OBJ + 三向 orbit + 拓扑/回读报告 |
| `prompt [manifest\|plan\|critique\|repair]` | 离线导出固化 Prompt |
| `serve` | MCP 风格 stdio JSON-RPC 服务（见 §11.2） |

### 11.2 MCP stdio JSON-RPC（`serve.rs`）

协议：`initialize` 返回 `protocolVersion: 2024-11-05`、capabilities.tools、`serverInfo`；`tools/list` 返回工具清单（当前 `inputSchema.properties` 为空对象，参数约定由 Prompt/示例承载）；`tools/call` 分派到 `call(ctx, name, args)`。逐行读 stdin、逐行写 stdout 并 flush；**stdout 是 JSON-RPC 通道，所有诊断信息必须走 stderr**（`sketch_from_text` 的 `eprintln!` 即此约定）。`Ctx { doc, ex, last_downgrade }` 是单会话内存状态。

| 工具 | 作用 | 关键参数 |
|---|---|---|
| `inkforge_inspect` | revision / layers / regions / objects（含 origin、locked、has_paint）/ audit | — |
| `inkforge_apply` | 执行命令批次，返回 `ok / revision / changed / escalated` 或 `rejected` | `batch` |
| `inkforge_sketch` | Ink JSON → 零模型规整 | `ink` |
| `inkforge_recognize` | 文字域路由，返回候选 | `ink` |
| `inkforge_generate` | `LocalGenProvider` 局部生成 + 原子提交 | `intent` |
| `inkforge_displaylist` | IR 文本 → 批次，写 `last_downgrade` 供后续门禁 | `text` |
| `inkforge_measure` | 96×96 光栅 + 6×8 网格 measure 摘要 | — |
| `inkforge_csg` | 凸半空间布尔 + audit 阻断 + STEP/STL | `op / name / size / radius` |
| `inkforge_hull` | 参数化放样船壳（可覆盖 `HullSpec` 各参数） | `name / length / beam / depth / thickness / stations / profile_samples` |
| `inkforge_render` | 渲染 PNG + 确定性自检 | `width / height / name` |
| `inkforge_effect` | SVG 经 resvg 出效果图 + 四路闭环报告（需 `resvg`） | `width / height / name` |
| `inkforge_sphere` | icosphere 三角球渲染 + 命令批次（需 `skia`） | `size / subdivisions / name` |
| `inkforge_verify` | 四路一致性闭环 + Hard Gates（需 `resvg`） | `width / height` |
| `inkforge_deliver` | 第一条可见闭合轮廓 → STEP + 工程四视图 + scene JSON | `name` |
| `inkforge_prompt` | 离线取 Prompt | `kind` |
| `inkforge_undo` | 回退一个原子批次 | — |
| `inkforge_export` | 取 `svg / dxf / step / drawing / scene` 文本预览 | `format` |

`examples/*.jsonl` 是 JSON-RPC 逐行会话脚本：`INKFORGE_OUT=output ./target/debug/inkforge serve < examples/test-lifeboat.jsonl` 即可重放一整套"手绘种子 → 图层/参数 → 图元批次 → 复核 → 交付"流程。

---

## 12. 质量基线与测试策略

### 12.1 测试层次

| 层 | 位置 | 覆盖 |
|---|---|---|
| 单元测试 | 各 crate `#[cfg(test)]` | 笔迹不丢、路径往返、色解析、可见性过滤、Provider 确定性/降级、约束求解、特征树失效、STEP 回读、拓扑水密、Prompt 版本、IR 无损 |
| 集成/黄金回归 | `render/tests/golden.rs` | 需 `--features resvg`：IR 反查 / tiny-skia vs resvg < 0.005 / DXF / Hard Gates / override_slot |
| CLI 门禁 | `inkforge validate` | 80 例（20 抖动直线 + 20 歪方块 + 20 近圆 + 20 涂鸦负样本） |
| 场景回放 | `examples/*.jsonl` + `serve` | 三大测试题端到端 |

常用命令：

```bash
cargo test --workspace
cargo test -p render --features resvg
cargo test -p inkforge --features full
cargo build -p inkforge --features full
INKFORGE_OUT=output ./target/debug/inkforge hull lifeboat_hull_loft
INKFORGE_OUT=output ./target/debug/inkforge serve < examples/test-lifeboat.jsonl
```

### 12.2 已归档实测基线

`output/validation.json`（80 例）：`recall=1.0000`、`regularity=1.0000`、`false_correction_rate=0.0000`、`hot_path_p95_ms=0.0425`，四项门禁（≥0.90 / ≥0.95 / ≤0.10 / ≤16ms）全 PASS。

`output/demo-report.txt`：4 笔画 → 1 组；零模型规整 4 图元耗时 250µs；`revision=3`；锁定闸拒绝 `ObjectLocked(5)`；来源分布 几何确定 4 / 模型推测 3 / 用户指定 2。

`output/pipeline-report.txt`：证据 `error=0.00609` 绑定 revision=3；约束求解 `rms 0.01308 → 1.76e-9`（5 次迭代，`dof=1`）；特征树 `base_length 100→130` 使挤出深度 `8.00→10.40`，失效场景 `valid=2 failed=1` 且恢复后 `valid=3`；3D 挤出 12 三角面、体积 63677.2 mm³。

`output/deliver-report.txt`：critic 2 轮 best score `0.00305`；STEP AP203 6 面 / 8215 字节，读回 `faces=6 shell=1 solid=1`、体积 `48982.45`、相对误差 `1.49e-16` → Pass；降级自检 `degraded-local`。

README 归档的三大核心测试题（960×640 与 480×320 双分辨率像素差、WCAG 最低值、Hard Gates 全 PASS）：救生艇结构总图 / 救生艇钢笔素描 / 救生艇 3D 放样 / 毛驴钢笔素描 / 阿里巴巴简笔画 / 钢笔素描 / 水墨写意 / 油画风格，共 8 项。历史旧测试已归档至 `examples/archive/`。

### 12.3 固定测试集与产物目录

- `examples/`：当前三道测试题 + `display-list-demo.json` / `provider-batch.json` / `ink-sample.json` 夹具；`examples/archive/` 为历史会话。
- `output/`：验证渲染图、场景 JSON、DXF/SVG/STEP/STL/OBJ、orbit 视图、diff 热力图、离线 3D 查看器 `lifeboat_3d_viewer.html`（零外部 CDN/JS 依赖）与各类 `-report.txt`。**注意 `output/` 随仓库一起分发，属于"证据快照"而非构建产物，不应被 CI 当作源码。**
- `tools/vendor_fetch.py`：把 cargo 下载的 `.crate` 解包成 `registry/src` 形式，跳过 utime（沙盒限制），配合 `cargo fetch` 循环补全离线依赖。

---

## 13. 端到端数据流示例

以 `examples/test-lifeboat.jsonl` 为例，一次完整会话的顺序：

1. `initialize` → 建立 MCP 会话。
2. `inkforge_sketch`（Ink JSON）→ `sketch_from_text` → `Router::route` → `geom-snap` → `make_batch` → `Executor::apply`，`doc.ink` 保留全部笔迹，`revision=1`。
3. `inkforge_apply`（批次 1）→ `viewport [0,0,960,640]`、`layer hide default`、`add 背景/图框/结构/标注` 并声明 role、`param thickness/length/beam`、`add_object` 若干带 `paint` 的图框/底色/曲线。
4. 后续批次继续叠加结构、剖面、标注、语义实例；每次 `revision` 必须严格递增匹配，锁定对象不可改。
5. `inkforge_verify` / `inkforge_effect` → `build_display_list` → SVG / tiny-skia / DXF 三路执行 + resvg 复核 + `evaluate_gates`（以几何层 RGBA 作 WCAG 背景采样）→ `SvgVerifyReport`。
6. `inkforge_deliver` → `first_profile` → `solid_from_profile` → STEP + 工程四视图 + scene JSON；`inkforge_hull` 可另行产出真 3D 放样实体。
7. 任一步出错可 `inkforge_undo` 回退一个原子批次，笔迹永不丢。

---

## 14. 设计权衡、已知缺口与演进建议

### 14.1 版本口径不一致（应最先修）

| 位置 | 标注 |
|---|---|
| `Cargo.toml [workspace.package]` | `0.1.0` |
| `README.md` / `docs/测试图质量收口报告.md` | `v0.6.0` |
| `docs/渲染后端方案.md` / `docs/Canvas能力与渲染后端定位.md` / `docs/LLM交互协议与离线Prompt.md` | `v0.5` |
| `inkforge` 无参帮助文本 / `serve::initialize` 的 `serverInfo.version` | `0.4.0` |
| `examples/display-list-demo.json` 的 `version` / `canvas.rs` 注释 | `0.4` |

建议：定义单一 `INKFORGE_VERSION` 常量（由 `env!("CARGO_PKG_VERSION")` 或构建脚本注入），CLI、MCP `serverInfo`、IR 导出、文档页脚统一读取；发布时按语义化版本升 workspace version。

### 14.2 文档与代码不一致（核对后回写）

- `docs/LLM交互协议与离线Prompt.md` 写"默认 `INKFORGE_ENDPOINT=http://127.0.0.1:11434/v1/chat/completions` 即可完全离线"；**代码 `CurlProvider::default()` 实际默认 `https://api.openai.com/v1/chat/completions`**，本地 Ollama 需显式设置环境变量。
- `docs/渲染后端方案.md` 的 M3（`skrifa` + `rustybuzz` 文字轮廓栈）/ M4（原生窗口前端 + `RasterLayer`）标记为未完成，与当前代码一致；但 README 已按 v0.6.0 叙述，需统一"路线图状态"章节。
- README 称"零核心依赖工作区"成立（仅 `render` 可选外部依赖），但 `Cargo.lock` 含 `resvg` 全链路间接依赖，离线构建需 `cargo fetch` + `tools/vendor_fetch.py` 预置，文档应写明。

### 14.3 架构层面的诚实缺口

1. **IR 单一指令流有旁路**：`evidence::rasterize`、`drawing::first_profile/drawing_svg`、`layout::place_texts` 仍直接读 `Document`。它们输出不进四路闭环，但意味着"改 `Document`/`Element` 语义"时仍有多个解读点。建议把工程图与证据预览也改为消费 IR（或明确写入设计约束：旁路只做审计/制图，不参与交付一致性）。
2. **`flow.rs` 的 critic 循环未真正执行 provider 程序**：`apply` 回调里先 `Batch::from_json(program)` 只做契约验证（变量 `_program_ok`），随后构造了一个**固定的** `semantic_instance` 批次执行。这使演示循环可复现，但偏离"模型产程序驱动状态"的主设计，应标注为 demo 夹具或改为执行 provider 输出并保留区域约束改写。
3. **`RasterLayer` 尚无类型**：Prompt 与 docs 明确要求位图质感层标 `ModelGuess`、可剥离、不进 CAD，但 `Element` 无对应变体，约束只停留在协议层。M4 应补齐类型 + 导出门禁（DXF/STEP 显式拒绝）。
4. **文字栈缺口（M3）**：`tiny-skia` 后端跳过 `IrShape::Text`，文字只在 SVG/resvg 路径渲染（字体 `Noto Sans CJK SC` + 系统 fontdb）；因此"tiny-skia vs resvg"比对刻意限定为**几何通道**。`text_mismatch` 字段当前恒为 0.0。中文轮廓直出 tiny-skia 仍需 `skrifa` + `rustybuzz`。
5. **MCP `inputSchema` 为空**：`tools/list` 的 `properties` 是 `{}`，参数契约靠 Prompt 与示例约定，外部 agent 无法从协议自省参数。建议为每个工具补 JSON Schema。
6. **手写组件的适用边界**：`json::J` 为 `Vec<(String,J)>` 线性查找、对象无重复键校验；`parse_entities` 只解析自身 `to_step` 输出的 STEP 子集；`CurlProvider` 用 `curl` 子进程而非 HTTP 客户端；这些是"零依赖单二进制"的自觉取舍，接入外部生态前应评估替换。
7. **状态仅内存**：`Document` 无序列化/反序列化到磁盘的通用入口（`scene_json` 是摘要导出，不是完整快照）。`serve` 会话结束即丢失；长会话/崩溃恢复需要补 `DocumentSnapshot` 持久化格式。
8. **`audit` 与 `duplicate_iou` 的已知误差**：`docs/测试图质量收口报告.md` 诚实记录 `mesh3d::audit` 对 CSG 差集分解仍会阻断约 4% 误差；建议补的下一批门禁：接地约束、相对尺度一致性、越界/穿透检测、CSG 布尔差集残差。

### 14.4 建议的演进顺序

1. 统一版本号与 MCP `inputSchema`（低成本、消除对外歧义）。
2. 把 §14.2 的文档偏差回写，并让本文件与 `docs/文档体系与维护规范.md` 成为发版检查项。
3. 明确并收编 IR 旁路；修正 `flow.rs` 演示循环与真实循环的边界标注。
4. M3 文字轮廓栈（`skrifa` + `rustybuzz`）→ 打通 tiny-skia 中文直出，`text_mismatch` 改为真实指标。
5. M4 `RasterLayer` 类型 + 导出门禁 + 可选原生窗口前端。
6. 补 4 项"专业性"硬门禁，并把 `DowngradeReport` / `HardGateReport` / `SvgVerifyReport` 汇成单一交付准入报告。

---

## 15. 附录

### 15.1 目录结构

```
inkforge-main/
├── Cargo.toml / Cargo.lock           # workspace + 依赖锁定
├── README.md                         # 入口、变更、测试题、快速运行
├── crates/                           # 13 个 member crate（见 §2.3）
├── docs/                             # 技术设计文档（本文件）+ 4 份专题报告 + 文档体系规范
├── examples/                         # 三大测试题 JSONL、IR/批次夹具、archive/
├── output/                           # 已归档验证产物与报告（证据快照）
└── tools/vendor_fetch.py             # 离线依赖解包脚本
```

### 15.2 术语表

| 术语 | 含义 |
|---|---|
| **Ink** | 原始笔迹真源，永不删除、永不作为像素 |
| **SceneObject** | 规整/生成后的结构化图元，带来源、置信度、锁定、层、槽位覆盖 |
| **Batch / Command** | 原子命令批次与命令词汇表，模型与 MCP 的唯一写入方式 |
| **DisplayList IR / DisplayOp** | 唯一绘制指令流与单条指令，四路后端的共同契约 |
| **DowngradeReport** | 无损声明闭环：能力无法原样执行必须计数，非零阻断交付 |
| **Hard Gates** | 6 项零模型确定性构图/卫生门禁 |
| **RenderPurpose / Theme** | 视图用途（Draft/Diagnostic/Delivery）与配色（Delivery/Diagnostic） |
| **supersedes / slot_overrides** | 旧对象取代声明 / 语义模板命名槽位替换 |
| **watertight** | 水密封闭 2-流形：边界边 0、非流形边 0、绕序一致、χ=2、有向体积>0 |

### 15.3 本文档的验证边界

本文件描述的是 2026-12-28 代码快照的**静态结构**；所有数字型"实测"均引自仓库内已归档的 README、`output/*-report.txt`、`output/validation.json` 与既有 docs，未在本环境重新编译或运行测试。若后续修改 `SnapOptions` 默认值、`HardGate` 阈值、`HullSpec` 参数或 feature 组合，应同步更新 §2.4、§5.2、§7.3、§8.2 与 §12.2。

---

> 以下为本文档之后的落地与核实（追加，不替代上文分析）。

## 16. 追加：关系构图层与真实 critic 闭环落地

> **日期**：2026-12-28
> **锚定**：`inkforge` @ `main` / 基线 `dec95b1`（dirty，改动未提交）
> **路径**：`crates/kernels/src/layout.rs`、`crates/commands/src/compose.rs`、`crates/commands/src/lib.rs`、`crates/motifs/src/lib.rs`（`content_bbox`）、`crates/ink-core/src/lib.rs`（`Document::names`、`map_path_d`）、`crates/providers/src/{lib.rs,critic.rs,prompts.rs}`、`crates/app/src/{flow.rs,serve.rs}`、`crates/render/src/png.rs`、`tools/gen_compose_example.py`、`examples/test-compose-scene.jsonl`
> **验证**：本节数字均为本环境重新编译、运行所得（`cargo test --workspace`、`-p render --features resvg`、`-p inkforge --features full` 全绿；8 道示例经 `serve` 重放）

### 16.1 动机

上限分析结论：画面质量由“谁写程序 × 谁评判”决定，引擎此前只抬高下限。命令层只有绝对坐标图元，模型须手算坐标（三道测试题批次 26–136 KB）；§14.3-2 记录的 `flow.rs` critic 循环并不执行模型程序。本轮先补引擎侧杠杆最大的两项：关系词汇 + 真实闭环。

### 16.2 `kernels::layout`

- 变量：每个可动部件 `(x0, y0, w, h)`；固定参照（已有对象、区域、canvas）只读。
- 目标：\(\min \tfrac12 \sum_i w_i (x_i - h_i)^2\)，等式行 = 0、不等式行 ≥ 0；尺寸分量权重为平移的 \(10^4\) 倍（欠约束时优先平移，不拉伸）。
- 解法：KKT 有效集。有效行上解 \((A W^{-1} A^\top + \varepsilon I) y = -(A h + c)\)，\(x = h + W^{-1} A^\top y\)；不等式乘子 \(y<0\) 则出集，违反最严重者入集。
- 报告：残差超 0.01 的关系按 tag 列为冲突；有效行 RREF 行空间外的分量列为欠约束（`名称.x0/y0/w/h`）。

### 16.3 `compose` 命令契约

- 关系词汇在 `commands::compose` 降为 `Linear / Attach / Inside / Aspect / Distribute`，`front` 单独做遮挡拓扑（成环或作用于两个已有对象则拒绝）。
- 关系作用于**画出来的范围**：首版把语义模板盒当作约束盒，渲染发现等比模板在 `min(w,h)` 正方形内贴底绘制，人物被画矮（关系写“人高 = 1.15 × 驴高”，画面人约为驴的一半）。修正为：`motifs::content_bbox` 取模板内容范围，求解后反推锚框；等比模板自动加固有宽高比，强行指定 `aspect` 判冲突。区域蒙版按内容范围检查。
- 落地复用 `add_object` 的全部契约（图层、隐藏层只读、有限性、置信度、区域）；冲突 → `ContractError::Unsatisfiable`，整批回滚。

### 16.4 §14.3-2 核实与修复：critic 循环

- 改为执行 provider 原程序。首跑 0 轮：三轮全被拒，原因为本地 provider 对等比模板同时给 `w`/`h` → `Unsatisfiable(树林@4.w; 树林@4.h; 树林@4.模板固有比例)`。旧实现因执行写死批次掩盖了“程序被拒”这类问题，且拒绝原因不可见。
- 修复：`LoopReport::rejections` 记录拒绝原因并回灌下一轮；`LocalProvider` 只约束高度，`request_id` 含意图哈希（撤销后重试不被幂等闸误拒；意图完全相同则如实拒绝）。
- 复跑：2 轮，rev5 score 0.06392 保留；rev6 因重复叠加门禁 +3 自动撤销；第 3 轮同意图 `DuplicateRequest`。

### 16.5 核实：既有测试题复测

| 测试题 | 960×640 | 480×320 |
|---|---|---|
| 阿里巴巴 4 风格、毛驴素描、救生艇素描 | 与 README 一致，PASS | 与 README 一致，PASS |
| 救生艇结构总图 | WCAG 4.86，PASS | **WCAG 3.99，FAIL** |
| 关系构图场景（新增） | mismatch 0.00029，WCAG 8.42，PASS | mismatch 0.00060，PASS |

救生艇结构总图在 `dec95b1` 原始代码（独立 worktree 构建）上复测结果相同，属既有问题，README 原记录 `5.73 / 4.66 PASS` 已过时；README 已更正，修复待办。

### 16.6 仍未解决（下一步）

1. 视觉/语义评估器：Hard Gates 仍只查卫生项，critic 循环无法向“更好看/更像”爬升。
2. 关系持久化与关系门禁：关系目前只在落地时生效，后续 `object transform` 可破坏接地/对齐而不被发现。
3. motif 库表达力：关系能把部件摆对，但模板本身仍是简笔几何（约 8 类）。
4. 3D 建模内核（NURBS / 通用 B-rep）。

### 16.7 追加：关系持久化、关系门禁与 relayout（落地 §16.6-2）

> **本节锚定**：2026-12-28 · `main` @ `dec95b1`（dirty，未提交）· 路径：`crates/kernels/src/layout.rs`、`crates/commands/src/{compose,lib}.rs`、`crates/ink-core/src/lib.rs`、`crates/app/src/serve.rs`、`crates/providers/src/prompts.rs`

- **持久化**：`Document.relations: Vec<RelationRecord{tag, json}>`，随 snapshot/undo 回退。`compose` 落地时写入全部非 `front` 关系，以及部件级 `w` / `h` / `aspect` 与 `region` 包含关系；tag 追加 `@{落地前 revision}`，在文档内全局唯一（如 `on(毛驴,地面)#4@0`）。
- **关系门禁**：`Executor::run` 在批次末调用 `compose::check_relations`，把全部对象固定后用 `layout::check(tol=0.05)` 逐条复核。不成立的关系 → `ContractError::RelationBroken(tag 列表)`，整批拒绝。引用对象已删除的关系自动失效，记入 notes（“关系随对象删除失效”）。
- **`relation` op**：`{"op":"relation","action":"delete","part"|"tag"}` 显式解除关系；无匹配 → `Parse("无匹配关系")`。
- **`relayout` op**：对列出的已有部件按「全部持久关系 + 本次新关系」重新求解。
  - 列出的部件可动，其余只读；锁定部件 → `ObjectLocked`。
  - 文字和等比模板自动带固有比例；零宽 / 零高的部件保持为 0。
  - 求解后重新落图：语义模板按新内容盒反推锚框，其余图元逐轴仿射映射。
  - 典型用法：同一批次先 `relation delete` 旧的地面高度，再 `relayout` 写入新高度，驴和人沿 `on` 关系一起下移，尺寸和水平位置不变。
- **模板归一化**：path / poly / line 模板按自身包围盒（path 取控制点包围盒，与 `element_bbox` 一致）归一化到 0..1，保证「部件盒 = 实测可视盒」，门禁复核不会误判。无跨度的维度自动带 `模板无宽度` / `模板无高度` 约束，例如竖线指定 `w` 会判冲突。
- **MCP**：`inkforge_inspect` 新增 `relations:[{tag, rel}]`，用来查找要解除的 tag。Prompt 仍为 `inkforge-ir-v2`（尚未发布），补充 op 9 `relation`、op 10 `relayout` 与 RelationBroken 说明。
- **验证**：
  - 新增测试 5 条（`commands` 4 条、`app` 1 条）。
  - 变异检查：去掉批次末复核后，3 条关系测试失败。
  - 全工作区测试、`--features full`、`render --features resvg` 全部通过，构建无告警。
  - 8 个示例重放结果与 §16.5 相同（仅救生艇 480×320 WCAG 既有问题）；`deliver` 仍为 2 轮后 DuplicateRequest。

### 16.8 追加：语义模板 v2（色调角色 + 明暗叠层）与确定性视觉评估器

> **本节锚定**：2026-12-28 · `main` @ `dec95b1`（dirty，未提交）· 路径：`crates/motifs/src/{lib,art}.rs`、`crates/exporters/src/{ir,aesthetics}.rs`、`crates/render/src/resvg.rs`、`crates/app/src/{serve,flow}.rs`、`crates/providers/src/{critic,prompts}.rs`、`tools/gen_{motif_gallery,compose_example}.py`

- **动机**：之前 compose 出的场景明显不如手写示例。原因有两个：
  - 模板只有单色轮廓。
  - 显式 `paint` 会被整体套到全部部件上，开放折线（衣褶、裂纹）也被填色，形成色块。
  模型能把构图做对，但画面上限被模板质量卡住，循环里也没有“好不好看”的信号可以爬升。
- **模板 v2**：
  - 部件声明 `Ink` 色调角色：Primary / Secondary / Skin / Hair / Accent / Metal / Dark / Line，以及叠层 Shade / Light / Shadow / Glow / Spec。
  - 渲染时按 `motifs::palette(label)` 的分类调色板解析颜色。叠层用固定的半透明色，所以明暗关系不随调色变化。
  - 显式 `paint` 只覆盖主色（Primary 填色）、线色和线宽；`Stroke` / `Outline` 部件永远不填色（修复了开放折线被填色的问题）。
  - 交付主题下，主色带纵向渐变（顶部 +10%，底部 −12%）。线宽按锚框高自适应：`(h·0.0065).clamp(0.8, 2.4)`。诊断主题不画叠层。
  - 接触阴影（`Ink::Shadow`）照画，但不进入 `to_segments` / `content_bbox`，所以不影响关系求解和门禁复核。
- **模板集**：
  - 重画：人物（阿里巴巴、大盗）、毛驴、山洞、树、山。
  - 新增：树林、棕榈、油罐、四十大盗与油罐、宝箱、太阳、云、岩石、灌木。
  - 等比模板扩到人物 / 动物 / 树 / 棕榈 / 太阳 / 宝箱 / 油罐。
  - 总览图：`examples/test-motif-gallery.jsonl` → `output/effect-motif-gallery.png`。
- **视觉评估器 `exporters::aesthetics`**：
  - 确定性、零依赖。输出 0..1 的分项分和加权总分，外加点名部件的中文修改建议，例如“毛驴#7 悬空：脚下没有承托面（用 on 关系落到地面上）”。
  - 几何项：subject_scale 主体占画面高 30%~70%（优先选角色类）、grounding 接地（扁平物如地平线本身视为承托面）、framing 出画 / 贴边、tangency 相切、depth 前后景。
  - 栅格项：value_range 明暗跨度、focal 主体显著度与全图均值之比、color_harmony 饱和像素占比、clutter 边缘密度、balance 重心（无栅格时退化为几何重心）。
- **接入**：
  - `SvgVerifyReport.aesthetics` 随 resvg 闭环一起计算。MCP `inkforge_effect` / `inkforge_verify` 输出新增 `aesthetics` 字段。
  - `deliver` 的 critic 循环评分改为 `error + gate_score + (1 − aesthetic)`，证据串带 `aesthetic=…;advice=…`。`LocalCritic` 有建议时优先回灌前 2 条。
  - Prompt 方面：审阅阶段说明 AestheticReport 各项；规划阶段列出模板 label，并说明模板自带明暗与阴影。
- **实测**：
  - 新版关系构图场景：17 对象，4 批全约束，四路一致（960 / 480 像素差 0.00032 / 0.00065），WCAG 10.11，Hard Gates 全 PASS，视觉总分 0.991（focal 0.90，其余满分）。
  - 模板总览图不是构图，被正确判为大面积悬空，总分 0.799。
  - `deliver` 起步场景总分 0.735，建议回灌为“主体偏小：兔子…”。
- **验证**：
  - 新增测试 10 条，覆盖：
    - aesthetics：评分区分、浮空物豁免、栅格对比、地平线承托。
    - ir：显式填色只覆盖主色、开放笔触不填色、诊断主题不画叠层。
    - motifs：阴影排除出几何、色调角色均可解析。
    - critic：优先采用视觉建议。
  - `compose_region_keeps_parts_inside_mask` 的容差由 1e-6 放宽到 1e-3：树林改成等比模板后，内容盒经方形锚框映射有 2.4e-5 的求解残差，关系复核容差为 0.05。
  - 全工作区测试、`render --features resvg`、`inkforge --features full` 全部通过；9 个示例重放无错误。
- **仍未解决**：
  - 评估器是启发式代理，不等于审美。focal / balance 阈值靠两张图标定，需要更多正负样本。
  - 救生艇 480×320 的 WCAG 3.99 仍是既有问题。

### 16.9 追加：本地模型默认接入（macOS omlx / Windows Ollama）与真实模型首测

> **本节锚定**：2026-12-28 · `main` @ `dec95b1`（dirty，未提交）· 路径：`crates/providers/src/{http,critic,prompts}.rs`、`crates/commands/src/compose.rs`、`crates/app/src/flow.rs`

- **默认后端**（取代 §11 环境变量表中的 OpenAI 默认值；同时解决 §14 记录的“文档写默认 Ollama、代码默认 OpenAI”不一致）：

  | 平台 | 端点 | 鉴权 | 模型 |
  |---|---|---|---|
  | macOS | omlx：`http://127.0.0.1:{port}/v1/chat/completions`，port 取自 `~/.omlx/settings.json` 的 `server.port`（缺省 8000） | 运行时读取同一文件的 `auth.api_key`，不入库 | 向 `/v1/models` 自动发现第一个对话模型（跳过 omlx 标注为 audio / embedding 的模型，以及名字含 embed / asr / tts 的模型） |
  | Windows / Linux | Ollama：`http://127.0.0.1:11434/v1/chat/completions` | 无 | 同上 |

- **环境变量覆盖**：`INKFORGE_ENDPOINT`、`INKFORGE_MODEL`、`INKFORGE_API_KEY`（或 `INKFORGE_KEY_ENV` 指向的变量）、`INKFORGE_TIMEOUT`（缺省 180 秒，本地 27B 模型单次规划约 15~25 秒）。设置了 `INKFORGE_ENDPOINT` 后不再读取 omlx 的 key。
- **`CurlProvider` 重构**：
  - `plan` 与 `critique` 共用 `chat()`，请求带 `stream:false`。
  - 去掉 `<think>…</think>` 推理段（`strip_think`），再截取 JSON。
  - 模型名为空（服务没起来或没有对话模型）时，`ready()=false`，直接降级到本地。
- **模型可读性修复**（来自真实模型首测的失败形态）：
  - 状态摘要新增 `parts=[已有部件名]`。
  - 规划 Prompt 说明 `objects=[id:label]` 只是清单，id 和 label 都不能当部件名。
  - compose 的“未知部件”错误会列出可引用的名字（去重，最多 16 个），回灌给下一轮时模型能自行纠正。
- **诊断**：
  - `LoopReport.rejected_programs` 与 `rejections` 一一对应。
  - `deliver` 把每轮程序（含被拒绝的）写入 `output/deliver-programs.txt`。
  - 没有有效轮次时，报告显示“无有效轮次”，不再打印 `f64::MAX`。
- **首测**（本机 omlx · Qwen3.8-27B，意图“在背景区补一处树林”，3 轮）：
  - 修复前：3 轮全部被拒绝，引用了 `9:树林`（对象 id 加标签）和 `大山`（标签）。
  - 修复后：1 轮通过，包括 compose、region、inside、hint，并被保留（score 0.371）。审阅意见由真实模型给出，直接引用了视觉评估建议（主体偏小、悬空），说明 AestheticReport 能被模型读懂。另外 2 轮被契约正确拒绝：一次引用了无名对象“大山”，一次写了 `inside` 与 `right_of` 同一区域的自相矛盾关系。
  - 结论：本地模型能写出结构正确的关系程序，但关系语义仍会出错，依赖契约拒绝后回灌再纠正。
- **验证**：
  - 新增测试 4 条：
    - `platform_defaults_pick_omlx_on_mac_and_ollama_elsewhere`
    - `picks_first_chat_model_skipping_audio_and_embeddings`
    - `strips_reasoning_block_before_json`
    - `unknown_part_error_lists_referenceable_names_once`
  - 全工作区 107 条测试通过，`render --features resvg` 与 `inkforge --features full` 通过，构建无告警。

### 16.10 追加：模板数据化、模板参数、模型现场画模板与参考图矢量化

> **本节锚定**：2026-12-28 · `main` @ `dec95b1`（dirty，未提交）· 路径：`crates/motifs/{src/def.rs,src/trace.rs,src/assets.rs,assets/*.json}`、`crates/commands/src/{lib,compose}.rs`、`crates/app/src/{library,serve,flow,main}.rs`、`crates/exporters/src/aesthetics.rs`、`crates/providers/src/prompts.rs`
>
> 本节修正 §16.8 中的一项说法：模板不再是“手写在 `art.rs` 里的 Rust 代码”。`art.rs` 已删除，见下文“模板即数据”。

**动机**：模板本身也是画出来的，没有模板时应该降级为“自己生产模板”，而不是只能画虚线框。

**1. 模板即数据**
- 20 个内置模板迁到 `crates/motifs/assets/*.json`，编译期通过 `include_str!` 内嵌。
- 迁移前做了等价核对：逐部件、逐调色板比对迁移前后的模板，然后才删除旧代码。13 张既有出图逐字节一致。
- 模板格式（`MotifDef`）：
  - 基本字段：`name`、`match` 关键词、`fit`、`class`、`faces`、部分 `palette`。
  - `parts`：几何为 `d`、`ellipse`、`line`、`poly` 或 `polygon`；另有 `style`、`ink`、`line`、`w`、`slot`、`detail`。
  - `poses`：姿态名对应一组改动。
  - `base` 继承：按槽位 `replace`、`add`（可带 `before`）、`remove`。“大盗”就是从“阿里巴巴”派生，加了两件兵器。
- 路径只接受绝对坐标的 M/L/C/Z，坐标限制在 [-0.5, 1.5]；开放几何不能填色。解析器会拒绝不合格的输入并给出原因。
- 模板库是全局注册表，分用户模板和内置模板两部分。查找顺序：先精确名字（用户优先），再关键词。

**2. 模板参数**
- 实例的 label 可以带参数：`毛驴(facing=left, pose=walk, detail=1)`，也接受中文写法 `朝向=左`、`姿态`、`细节`。compose 部件的 `params` 字段会拼进 label。
- `facing`：对 x 镜像（`faces=front` 的模板不镜像）。
- `pose`：应用模板自带的姿态改动。目前有人物 `raise`（举手）和毛驴 `walk`（迈步）。
- `detail`：0 只留剪影，1 加明暗叠层，2 全细节（默认）。
- 效果图：`output/effect-motif-params.png`，由 `examples/test-motif-params.jsonl` 生成。

**3. 没有模板时的降级路径**
- **占位**：找不到模板的 label 画成虚线框。执行器在 notes 里报“无模板”。视觉评估新增一项“模板覆盖”（`template_coverage`，权重 0.12），有占位时扣分，并把它放在修改建议的第一条。
- **现场画模板**：新增 `define_motif` op。
  - 同一批次里注册后立刻可用。
  - 批次失败或只做校验（dry run）时，注册表通过 `MotifGuard` 回滚。
  - 内置模板名受保护，覆盖需要显式写 `"override":true`。
  - 定义随 `Document.motif_defs` 进入快照，撤销时一起恢复。
- **模板自检**（`motifs::lint`）：
  - 断开检查：把部件光栅化到 96×96 网格，求 8 连通分量。不在主体连通分量里的部件报“与主体不相连”，并给出间隙。贴着落地线的小物件（例如散落的金币）豁免。
  - 落地检查：character、prop、terrain 三类模板，最低点低于 0.93 时报“没落到底边”。
  - 结果写进 notes，并排在 `deliver` critic 反馈的最前面。
  - 内置模板全部通过；自检发现乌龟模板悬空 0.14，已整体下移修正。
- **模板库目录**：
  - 位置：`INKFORGE_MOTIF_DIR`，未设置时为 `~/.inkforge/motifs`（Windows 用 `USERPROFILE`）。
  - CLI、serve、deliver 启动时整目录注册，不用重新编译就能加模板。
  - `define_motif` 成功后，新增或改动的模板自动存为 `<名>.json`；设置 `INKFORGE_MOTIF_SAVE=0` 可关闭。
- **参考图矢量化**（`motifs::trace`，零依赖、确定性）：
  1. 判定背景：有透明通道时按 alpha，否则取边框最常见的颜色。
  2. 去掉原图自带的接触阴影，换成模板标准阴影。
  3. 用确定性 k-means 聚类前景颜色，面积小于 1.5% 的簇并入最近的簇。
  4. 堆叠成图层：第 i 层覆盖排名 ≥ i 的颜色，色块之间不会露缝。
  5. 提取像素边界轮廓：外轮廓与孔洞方向相反，在非零环绕规则下孔洞自然镂空。
  6. RDP 简化后转成三次贝塞尔，保留尖角。
  7. 按内容盒等比归一化，贴底居中。
  8. 按面积排名分配色调角色；剪影层为 detail 0，其余颜色层为 detail 1。
- **矢量化往返实测**（`crates/render/tests/trace_roundtrip.rs`）：把毛驴渲染成 320² 的图，矢量化成新模板，再渲染。剪影 IoU 0.929，平均颜色误差 14.6/255。演示图：`output/effect-motif-trace.png`，由 `examples/test-motif-trace.jsonl` 生成。

**4. 接口**
- CLI：
  - `inkforge motifs [名]`：模板库摘要，或单个模板的 JSON。
  - `inkforge vectorize <png> <名> [--colors N] [--class …] [--faces …] [--no-shadow]`：需要 skia 特性。
- MCP：
  - `inkforge_motifs`：列出模板库，或按名字取单个模板。
  - `inkforge_vectorize`：参数为 `path`、`name`、`colors`、`class`、`faces`、`shadow`、`save`。返回可直接使用的 `define_motif` JSON。
  - `inkforge_apply` 的返回新增 `saved_motifs`。
- 状态摘要新增 `motifs=[用户模板]`。规划 Prompt 新增：
  - op 11 `define_motif`：格式、部件字段、色调角色。
  - 派生写法，并给出毛驴和人物的槽位清单。
  - 参数语法。
  - “无模板时先 define_motif”。
- 契约错误 `AlreadyExists` 附带修正提示：已有部件要改位置用 relayout，新部件换个名字。

**5. 真实模型实测**（本机 omlx · Qwen3.8-27B，意图“在背景区画一头骆驼站在地面上”）
- 模型能用 `define_motif` 现场画出“骆驼”，同批用于 compose，并自动存进模板库。机制链路打通。
- 画质是短板。第一次画的模板四条腿与躯干断开，也没有驼峰。加入派生引导后，模型改用了毛驴的槽位名，脚也落了地，但仍是从零画的，头和尾巴与躯干断开。这个案例已收为自检的回归测试：旧的外接框检查漏掉了它，所以改成了网格连通性检查。
- 结论：本地模型能产出合格的模板结构，但造型能力有限。按质量从高到低，能把画质拉上去的路径依次是：参考图矢量化、从内置模板派生、自检反馈后重画。

**6. 仍未解决**
- critic 建议用 `label#id` 点名对象（例如 `ellipse#4`），模型会把它当成部件名引用，被契约拒绝。建议改为优先使用部件名。
- 矢量化只有色块层次，没有线稿和笔触语义；槽位按颜色命名（`color_i`），不是按部位，所以派生只能整层替换。
- 姿态目前只有 raise 和 walk 两个，要扩充需要逐个模板补 `poses`。

**验证**：
- 新增测试：
  - motifs：参数解析、路径规范化、JSON 往返、派生与姿态、自检、矢量化 4 条。
  - commands：`define_motif` 的同批使用、回滚、内置保护、自检 notes；无模板报告；`AlreadyExists` 提示。
  - render：skia 矢量化往返。
  - app：模板库落盘、模板库列表、MCP 模板落盘与列表、MCP 矢量化。
  - exporters：占位扣分。
- 通过情况：
  - 默认特性下全工作区 126 条测试通过。
  - `render --features resvg` 12 条、`render --features skia` 10 条、`inkforge --features full` 9 条，全部通过。
  - 构建零告警。
  - 全部 `examples/test-*.jsonl` 回放成功，既有出图逐字节不变。
  - `deliver` 在真实模型下跑通。

### 16.11 追加：模板快速调整（相对变换、关节、附属部件、实例口令、预置目录、预览）

> 锚定：2026-12-28 · 分支 `main` @ `dec95b1`（工作区未提交）· 关键路径 `crates/motifs/src/def.rs`、`crates/app/src/library.rs`、`crates/providers/src/prompts.rs`、`motifs/`、`.cursor/skills/inkforge-motif-tuning/SKILL.md`。

**1. 动机**：模板坐标本来就是 0..1 的相对坐标，所以“转多少度、放大缩小、换色、毛驴转头”都可以写成对已有几何的相对变换，不必重画部件。这样模型或人只需一行口令就能调模板，调好后存成新模板以后复用。

**2. 相似变换 `Xform`**（`def.rs`）
- 字段：`rotate`（度，屏幕上顺时针为正）、`scale`（等比 0.1..5）、`dx`/`dy`、`mirror`、`pivot`（坐标 `[x,y]` 或关节名）。
- 绕支点按 镜像 → 缩放 → 旋转 → 平移 的顺序作用。对三次贝塞尔控制点和椭圆（含 `rot`）都是精确的，不做折线近似。
- 支点优先级：显式 pivot > 与整个 key 同名的关节 > 首个槽位的关节 > 所选部件外接框中心。
- key 可以是槽位、`+` 连接的组（`neck+mane+head`）或 `*`（全部）。
- 关节随所在槽位一起变换，所以多个变换依次叠加时支点始终正确（例如低头先转整段脖子，再转头）。

**3. 模板数据新增**
- `Delta.transform`：派生和姿态都可以只写变换，在 replace/add/remove 之后应用。例：`回头毛驴 = base 毛驴 + head.mirror`。
- `joints`：槽位转动支点。毛驴有 head、neck、tail 和四条腿；人物有 neck、arm_l、arm_r。
- `PartDef.of`：附属部件（眼、耳、口鼻属于 head）。变换、replace、remove 都包含附属部件；`override_slot` 只换本体。
- 毛驴新增 `neck` 槽位，以及姿态 `look_back`、`head_down`、`head_up`；人物新增 `tilt`。姿态可以用 `+` 叠加。
- 毛驴和人物数据补了 `of` 和 `joints`。实测既有 14 个示例产物逐字节不变。

**4. 实例口令**（label 参数，不改模板文件）
- 整体：`rotate`（绕内容中心转，非 floating 类转完重新落地，阴影不跟着转）、`scale`（以底边中点为支点）、`mirror`（与 facing 叠加）。
- 换色：`primary=#hex` 或 `颜色=棕`。色调角色有中文别名，并支持 15 个颜色名。
- 局部：`head.rotate=-25`、`neck+mane+head.rotate=40`、`arm_r+hand_r.rotate=-70`、`tail.mirror`。
- 处理顺序：姿态 → 局部变换 → 整体缩放/旋转 → 细节过滤 → 朝向镜像。
- 自检：`check_params` 报出未知键、未知姿态、未知槽位，并列出可用项。执行器把结果写进 notes（前缀 `模板参数：`）。`define_motif` 里引用了不存在槽位的 transform 会被拒绝，并回滚注册。
- 模板自检扩展到每个姿态。实测发现：骆驼的头加了 0.9 倍缩放后，在 `head_down` 姿态里和脖子脱开，而基础造型的自检没报。现在会报“姿态 X：部件与主体不相连”，并已收为回归测试。

**5. 目录与预置**
- 工程预置目录：仓库 `motifs/`（可用 `INKFORGE_PRESET_DIR` 覆盖），先加载。
- 用户库：`~/.inkforge/motifs/`（可用 `INKFORGE_MOTIF_DIR` 覆盖），后加载，可以覆盖预置；`define_motif` 保存到这里。
- `inkforge motifs` 和 `inkforge_motifs` 的返回新增 `source` 字段（builtin / preset / user / document）。
- 首批预置 10 个：骆驼（双峰躯干，派生自毛驴）、马、回头毛驴、指路人、老人、金宝箱、枫树、雪山、夕阳、乌云。
- 白兔试过但没收：内置兔子仍是老式线稿，换色看不出区别。
- 测试 `preset_templates_all_load_and_pass_lint` 保证每个预置都能加载、通过自检（含每个姿态）和 transform 槽位校验。

**6. 预览与提示**
- `inkforge preview LABEL... [--name N]` 和 MCP 工具 `inkforge_motif_preview` 把模板排成网格出图，每次最多 24 个，并附带占位、参数和自检 notes。内容被姿态甩出单位框时，按实际画出范围缩进格子。
- 规划 Prompt 新增“快速调整口令”：参数表、自然语言对照（回头→look_back，低头→head_down，指路→arm_r+hand_r.rotate=-70 等），以及 `define_motif` 的 `transform` / `joints` / `of` 写法。
- 项目技能 `.cursor/skills/inkforge-motif-tuning/SKILL.md`：口令速查、“预览 → 调 → define_motif 保存”的流程、目录说明。
- 演示：`examples/test-motif-tuning.jsonl` 生成 `output/effect-motif-tuning.png`。

**7. 仍未解决**
- 变换只是刚体加等比缩放，不能弯曲部件（比如尾巴弯成弧线需要重画 path）。
- 只有毛驴和人物标了关节；其他模板做局部变换时，支点退回部件外接框中心。
- 预览格子的长 label 文字会和相邻格子重叠。

**验证**（本节新鲜运行）：
- 默认特性下全工作区 134 条测试通过；`render --features resvg` 12 条、`render --features skia` 10 条、`inkforge --features full` 10 条，全部通过，零告警。
- 新增测试：变换精确性、实例口令解析与整体镜像、转头带附属部件、整体旋转落地与缩放、定义/姿态/关节往返、参数自检、姿态自检、执行器参数 notes 与槽位校验、预置加载。
- 全部 `examples/test-*.jsonl` 回放无错误，既有 14 个产物与基线逐字节一致（回放时把 `INKFORGE_PRESET_DIR` 和 `INKFORGE_MOTIF_DIR` 都指向空目录）。

### 16.12 追加：让本地模型可靠地产出模板（对照实验、`through` 关键点、派生强制、降级查库）

> 锚定：2026-12-28 · 分支 `main` @ `dec95b1`（工作区未提交）· 模型 omlx `Qwen3.8-27B-Abliterated-MLX-oQ4e-mtp` · 关键路径 `crates/motifs/src/def.rs`、`crates/providers/src/{lib.rs,prompts.rs}`、`tools/motif_prompt_exp/`。
> **本节更正 §16.10-5 的结论**。原结论“本地模型能产出合格的模板结构，但造型能力有限”只基于一次笼统意图的测试，不成立。下面的对照实验表明，瓶颈在输出格式和结构信息，不在模型能力。

**1. 外部分析的核对**（用户 2026-12-28 提供的骆驼 Prompt 分析）
- **成立：降级路径只认写死的关键词。** `LocalProvider` 只认兔子、乌龟、大山、树林、山、树，所以模型调用失败后，“骆驼”直接得到 `BadOutput`。已修，见第 4 条。
- **成立：最重要的洞见。** 给出精确的解剖坐标（峰顶、鞍凹、接地线）是可靠出图的关键。已经迁移到模板体系，见第 2、3 条。
- **已过时：“`motif()` 关键词表没有骆驼，只能退回虚线框”。** 模板自 §16.10 起已经是数据：有 `define_motif`、工程预置 `motifs/骆驼.json`、用户库。
- **已过时：“CurlProvider 默认走 OpenAI、key 为空就不可用”。** 自 §16.9 起，macOS 默认走 omlx（端口和 key 读自 `~/.omlx/settings.json`），其他平台走 Ollama 并自动发现模型，不需要 `OPENAI_API_KEY=ollama`。
- **未采纳：用场景级 v1 绝对坐标直接画骆驼。** 那样每次都要重画，画出的东西也不可复用，还绕开了 compose 关系。可靠性的手段是对的，但应该落在单位框里的模板上，画一次就能复用。

**2. 对照实验**（`tools/motif_prompt_exp/run.py`；同一系统提示词，temperature 0.6，每档 3 次；用结构自检加人工看图评判）

| 档 | 意图给了什么 | 结构自检 | 双峰 |
|---|---|---|---|
| A | 只说“画双峰骆驼模板” | 0/3 通过（断开、缺姿态） | 0/3 |
| B | base 毛驴 + 连接点 + “两峰比鞍部高 0.1”，手写 `d` 控制点 | 3/3 | 0~1/3（单峰或平背） |
| C | B + 关键点规格卡，手写 `d` | 3/3 | 3/3 |
| D | 信息同 B，轮廓改用 `through` 关键点 | 3/3 | **3/3** |
| E | 规格卡 + `through` | 3/3 | 3/3，最平滑 |

图：`output/exp-camel-prompt-ABC.png`、`output/exp-camel-prompt-DE.png`。B 和 D 给的信息完全相同，只差输出格式，结果从 0~1/3 变成 3/3。可见模型的空间理解够用，难在同时手写三次贝塞尔控制点。

**3. 引擎改动**
- **新增部件几何 `through`**（`def.rs::through_d`）：按顺序给关键点，可以带名字（`[x,y,"峰1顶"]`），末尾写 0 表示尖角。引擎用 Catmull-Rom 算法（切线 = (下一点 − 上一点)/6）拟合成闭合或开放的三次贝塞尔，落成 `d`，所以 JSON 往返无损。
- **规划提示词**：
  - 轮廓首选 `through`。
  - 意图里给了规格卡时，逐点照抄。
  - 四足动物和人物必须 base 派生，并附上毛驴和人物的连接点坐标。
  - 骆驼示例改成只 replace body 的 `through` 写法。
- **自检新增两项**（都来自真实模型的失败输出）：
  - 填充部件没有面积（腿写成零宽的闭合线）。
  - 用户模板从零画、却和某个内置模板有不少于 4 个同名槽位时，提示改用 `"base":"毛驴"` 派生。

**4. 降级查库**
- `motifs::mentioned(text)` 从意图文本里找出提到的模板（名字或关键词，覆盖内置、预置、用户库），优先取最长命中（“山洞”不会被拆成“山”），按出现顺序返回。
- `LocalProvider` 改用这个函数。模板库里有骆驼时，降级也能画出骆驼；只有库里确实没有时才报未命中。
- `providers` 新增依赖 `motifs`，不形成环（`motifs` 只依赖 `ink-core`）。

**5. 生产流程实测**（`inkforge deliver`，意图仍是笼统的“在背景区画一头双峰骆驼站在地面上”，关掉预置目录、使用临时用户库）
- 改动前：从零画，4 条腿退化成零宽线；自检没报出来，坏模板直接入库。
- 只加 `through` 和面积检查时，躯干已用 `through` 画出双峰，但腿仍是零宽。
- 再加派生强制和连接点后连跑 3 次：3/3 双峰；2/3 从毛驴派生、只换 body，质量接近手写预置；1/3 从零画，结构连通但粗糙，正好就是新增派生提示要拦的情况。图：`output/exp-camel-deliver.png`。
- 场景层面仍有问题：critic 主要在批评 demo 原有的兔子、乌龟、矩形悬空，还有 `AlreadyExists`、`Unsatisfiable(above…)` 这类构图拒绝。这些属于 compose 层，不在本节范围。

**6. 结论与后续**
- 可靠出模板的三件事：一是从最接近的内置模板派生，只换有区别的部位；二是轮廓写成关键点，由引擎算曲线；三是需要精确或一致时，给出关键点规格卡。造型细节（明暗叠层、高光）仍然偏少，可以再在提示词里加“补 shade/light 叠层（`of` 宿主）”。
- 规格卡目前只是意图里的一段文字，引擎不会检查关键点是否命中。后续可以把规格卡做成数据，让自检报告每个关键点的偏差。

**验证**（本节新鲜运行）：
- 默认特性下全工作区 136 条测试通过；`inkforge --features full` 10 条、render 的 resvg / skia 特性测试全部通过，零告警。
- 全部 `examples/test-*.jsonl` 回放无错误，既有 14 个产物逐字节一致。
- 新增测试：
  - `through_keypoints_fit_smooth_cubics_that_pass_every_point`
  - 自检里的零面积和派生提示两条断言
  - `local_provider_draws_any_library_template_not_a_fixed_keyword_list`
  - 提示词断言

### 16.13 追加：真实比例、外貌变化、规格卡数据化、自动明暗、成品目录与构图层修复

> **日期**：2026-12-28 · **锚定**：`main` / 基线 `dec95b1`（工作区 dirty，未提交） · **真源**：`crates/motifs/src/def.rs`、`crates/commands/src/{lib,compose}.rs`、`crates/exporters/src/aesthetics.rs`、`crates/app/src/{flow,library}.rs`、`motifs/`、`motifs/成品/` · 起因：用户指出“几个 json 不够、每次都生成费劲、马和骆驼体型要放大、人物外表身高服饰要能变、规格卡只是文字、明暗偏少、构图被拒”。

**1. 派生 JSON 不是“描述”，是确定性展开；成品单独留存**

- 派生模板（`base` + replace/add/remove/transform）在注册时确定性解析，不经过模型，同一份 JSON 每次展开结果相同。
- 新增 `motifs::flatten(name)`：把派生链展开为独立模板（无 base；带已解析的调色板、部件、姿态、关节、身高；spec 置空；auto_shade 已烘焙为实际部件）。
- `inkforge bake [--out DIR]`：把每个预置展开到 `motifs/成品/<名>.json`，同时输出 `<名>.png` 缩略图、`总览.png`、`同比例.png`（≤3 米的模板按真实身高排列）。
- 回归测试 `baked_presets_are_up_to_date_and_render_identically`：成品 JSON 必须与当前 `flatten()` 逐字节一致；重新注册成品后，基础形态与每个姿态的 `unit_parts` 必须和原派生完全相同。改预置后忘记重新 bake，测试会失败（已手工验证过期检测）。
- 预置从 8 个扩到 16 个：马、白马、骆驼、驴驹、胖商人、高个卫兵、孩子、女子，加上原有的回头毛驴、指路人、老人、金宝箱、枫树、雪山、夕阳、乌云。

**2. 标称尺寸与 `true_scale`**

- 模板新增 `height`（米），沿 base 链继承；实例可用 `身高=` 覆盖（`height_of(label)`）。内置模板已标注身高，例如毛驴 1.7、人 1.85、兔 0.35、树 6。
- compose 新增关系 `{"rel":"true_scale","items":[...]}`：在每对之间生成线性约束 a.H = (ha/hb)·b.H（H 为内容框高度）。若有对象没有标称身高，整批拒绝，错误为“true_scale：X 没有标称身高…”。
- 马：height 2.25；腿 `stretch [1,1.22]`，躯干整体上移，耳朵缩小。骆驼：height 2.3；腿 stretch 1.35；带 9 点的 body 规格卡。
- `LocalProvider` 降级路径：≥2 个身高 ≤3 米的对象，最高者 h=70，其余由 true_scale 推出。

**3. 外貌变化（同一模板出多种人）**

- Xform 新增非等比拉伸 `sx/sy`（顺序：mirror → stretch → scale → rotate → translate）。轴对齐椭圆缩放半径；旋转后的椭圆转为三次曲线。
- 实例口令：`胖瘦=`（sx）、`高矮=`（sy）、`身高=`、`隐藏=槽位`（亦可写 `去掉`/`hide`）；槽位级 `.sx/.sy`。未知槽位进入“模板参数：…（可用：…）”回灌。
- 关节跟随：被选中部件的 slot 与关节同名时，该关节也一起变换（修复了头部变换后耳朵脱离的问题）。毛驴耳朵独立为 `ears` 槽（`of: head`），人物胡子独立为 `mustache` 槽。
- 人物预置：胖商人（袍+腰带 stretch 1.4）、高个卫兵（2.0 m，持矛）、孩子（1.15 m，去胡须，换发型，头放大）、女子（1.65 m，去胡须，头巾）。

**4. 规格卡数据化**

- 模板新增 `"spec":{"slot":[[x,y,"名"],...],"tol":0.02}`（不随派生继承，也不写进成品）。
- `check_spec`：检查当前层实际画出的部件（`drawn_parts`：base 解析结果 + 本层 remove/replace/add + 自身部件，在本层 transform 之前），计算每个关键点到该槽位自有部件轮廓（不含 `of` 附属件）的最近距离。
- `define_motif` 的 notes 附 “规格卡：「X」规格卡 a/b 点命中（容差…，最大偏差…）：slot.name (x,y) 偏 d[ ✗]”；未命中的点进入 lint：“规格卡未命中 n/m…应过 (x,y) 实偏 d”，并回灌给模型。
- `flow.rs` 从意图文本中解析规格卡（`parse_spec_card`：一行至少 3 个 `名 (x,y)`，用 → 连接）；模型的 define_motif 没自带 spec 时，用意图卡核对，并在报告中写“规格卡核对：”。
- 顺带修复：`to_segments` 对 Polygon/Ellipse 的闭合边方向写反（应为最后一点 → 第一点），曾导致缩放后的耳朵误报零面积。

**5. 自动明暗 `auto_shade`**

- 模型画的模板常只有平涂。当 define_motif 新增了填充部件却没有任何明暗叠层时，引擎自动设置 `auto_shade=true`，并在 notes 中说明。
- 暗部：月牙形。每个顶点沿内法线内缩 d·max(0, n·L)，其中 L=(0.45,0.89) 为左上光源的反方向，d=0.16·min(w,h)，法线做 8 边平滑；外轮廓 + 桥接 + 反向内轮廓组成环形多边形。高光：在若干候选位置放小椭圆，仅当完全落在轮廓内时才添加。
- 叠层的 `of` 设为宿主槽位（replace 列表时用被替换槽位），细节等级为 1，因此 `细节=0` 时会一起隐去。
- 迭代过程：水平带（边缘生硬）→ 等距内缩（像描边）→ 平移内缩（凹形骆驼失败）→ 法线月牙（采用）。

**6. 构图层修复（来自真实模型 deliver 复测）**

- **区域越界容差**：求解器残差使 visual min_x=199.99995，而区域左边是 200，旧的 1e-6 容差导致整批 OutsideRegion 拒绝。改为 EPS=0.01 px（`add_object` 与 compose 已有部件两条路径共用）。回归测试 `compose_on_region_edge_tolerates_solver_residual` 使用模型原始程序。
- **critic 只评新对象**：`aesthetics::evaluate_focus(…, focus)`：主体、接地、取景、相切只看本次意图新建的对象（id 大于循环前最大 id），不再被演示用的兔子/乌龟/矩形带偏。区域底边也算地面。测试 `focus_scores_only_the_new_objects_and_region_bottom_is_ground`。
- **override_slot 相对量**：模型对模板实例发 `override_slot {slot, patch:{rotate/scale/move…}}`（无 shape）时，旧实现报“缺 shape”。新增 `ObjectAction::TweakSlot`：把 `slot.k=v` 合并进实例 label，并用 `check_params` 校验。测试 `override_slot_accepts_relative_tweaks_on_motif_instances`。
- **锁定对象提示**：ObjectLocked 错误附说明：只能改本次新建的对象，原有对象可以当作 `on` 的承托面。

**7. 真实模型复测（omlx · Qwen3.8-27B，意图“人牵马 + 骆驼”）**

| 轮次 | best score（越低越好） | critic 关注点 | 契约拒绝 |
|---|---|---|---|
| dv1（修复前） | 0.31866 | 兔子#5 被当成主体，演示对象悬空 | OutsideRegion（求解残差） |
| dv3（修复后） | 0.13551（美学 0.978） | 骆驼只占 28%，建议放大 | `override_slot` 缺 shape → 已由 TweakSlot 支持 |

- 模型正确使用了 `true_scale`、`on(背景区)`、`rect#2` 引用，并在 dv2 中把意图里的规格卡照抄进 `"spec"`。
- 回放 dv3 rev6 程序得到 `output/exp-real-model-true-scale.png`：人、马、骆驼按身高比例站在区域底边上。程序没有给 h，绝对尺寸来自 hint，所以主体偏小。

**8. 验证（本轮新鲜结果）**

- `cargo test --workspace` 147 通过；`render --features resvg/skia`、`inkforge --features full` 通过；默认与 full 构建零警告。
- `examples/test-*.jsonl` 回放 14/14 产物逐字节一致（空用户库、空预置目录）。
- 成品过期检测测试通过；`output/effect-motif-tuning.png` 已用新预置重新生成。

**9. 仍未解决**

- auto_shade 是几何启发式，不理解体积结构（例如腿后侧应更暗），只能保证“有层次”，达不到手绘水准。
- 规格卡只核对“点是否在轮廓上”，不检查点的顺序和轮廓之间的区域，形状仍可能在关键点之间走样。
- 真实模型的 compose 程序常不写 h，主体占比依赖 critic 下一轮修正；可以考虑在 true_scale 组里没有 h 时由引擎补一个默认占比。

### 16.14 追加：真实模型复测 dv4~dv7 暴露的四个问题与修复

> **日期**：2026-12-28 · **锚定**：`main` / 基线 `dec95b1`（工作区 dirty，未提交） · **真源**：`crates/commands/src/compose.rs`、`crates/motifs/src/def.rs`、`crates/app/src/flow.rs`、`crates/providers/src/prompts.rs` · 意图与 §16.13-7 相同（人牵马 + 骆驼，按真实身高）

| 轮次 | best score | 暴露的问题 | 修复 |
|---|---|---|---|
| dv4 | 0.13041 | 无契约拒绝，但评审三轮都说“骆驼只占 28%”，模型只重写 true_scale、从不写 h，rev6 反而缩到 23% | 1. true_scale 默认尺寸 |
| dv5 | 0.13112 | 主体偏小的意见消失；评审把 `gate_score=0.0000`（扣分 0 = 全通过）读成“阻断级问题” | 2. 证据改写为 `gates=全部通过(扣分0)`，评审 Prompt 说明是扣分 |
| dv6 | 0.13693 | 评审正确读出“HardGate 全部通过”；relayout 想把马换到骆驼右边，被旧的 `right_of(骆驼,马)` 整批拒绝 | 3. 同类同对象的新关系取代旧关系 |
| dv7 | 0.13854 | 无构图拒绝（仅 `阿里巴巴` 没有 walk 姿态，按设计回灌“可用：tilt、raise”）；回放发现马和骆驼 `pose=walk` 时腿变回毛驴短腿 | 4. 继承姿态跟随派生变换 |

**1. true_scale 默认尺寸**：组内没有任何部件被 w/h 定住（只算 set、跨组 ratio；hint 不算）、且全是本次新建的部件时，`true_scale_default` 给组里身高最高者补 `h`。框取它 `on` 的区域，其次 compose region，再次画布。在框高的 15%~75% 之间对“全部关系仍可满足”二分取最大值；15% 都放不下时不补。notes 附 “true_scale 组没给 h：X 取 区域 Y 内可容纳的最大高度 h=…”。dv4 原程序回放：骆驼 h=213（约占画面 33%），三者正好排满 500 宽的区域，再大 5% 就不可满足（测试断言）。测试：`compose_true_scale_without_h_takes_largest_size_that_fits_the_region`。

**2. 扣分字段改名**：flow 的证据串原为 `gate_score={:.4}`，改为 `gates=全部通过(扣分0)`，有失败时写成 `扣分x:失败项`。评审 Prompt 增加一句：HardGates 的 score 与 gates 都是扣分，0 表示没有阻断问题；error 与网格误差越小越好。

**3. 新关系取代同类旧关系**（compose 与 relayout）：`rel_key` 由关系族（left_of/right_of 同为横向次序，above/below 同为纵向次序，其余按关系名）、prop/edge/axis 和涉及对象的无序集合组成；与本批新关系同键的旧关系被取代，批次失败时不删。这一条改变了 §16.7 的约定：以前改地面高度必须先 `relation delete`，现在直接重新 `set` 即可，其他旧关系仍受关系闸保护。旧测试 `relayout_moves_dependents_along_stored_relations` 相应改写：依赖部件未列入时仍只读，拒绝时旧关系保留。新测试 `new_relation_on_same_pair_and_axis_supersedes_the_old_one` 使用 dv6 的原样程序。

**4. 继承姿态跟随派生变换**：毛驴的 `walk` 以 `replace` 换上 base 坐标系下的腿；马和骆驼在派生层拉长腿、上移躯干，但旧实现只变换了 base 部件，走路时腿变回短腿、与躯干脱开。`follow_transform`：派生层有 transform 时，对继承来的每个姿态的 replace/add 部件套用同一组变换，支点按 base 全身部件和派生前的关节计算；派生层自己写的姿态不再套用。测试 `inherited_poses_follow_the_derived_transform`（修复前失败，已确认）。成品已重新 bake，预览 `output/effect-quadruped-walk.png`，dv7 回放 `output/exp-real-model-dv7.png`。

**验证**：`cargo test --workspace` 150 通过；resvg/skia/full 通过；默认与 full 构建零警告；示例回放 14/14 逐字节一致；成品过期检测通过。

### 修订记录

| 日期 | 内容 |
|---|---|
| 2026-12-28 | 追加 §16：关系构图层、critic 真实闭环、示例复测与救生艇 WCAG 既有问题 |
| 2026-12-28 | 追加 §16.7：关系持久化 / 关系门禁 / relation 与 relayout op（落地 §16.6-2） |
| 2026-12-28 | 追加 §16.8：语义模板 v2（色调角色 / 明暗叠层 / 显式 paint 只覆盖主色）、确定性视觉评估器接入 verify / MCP / critic |
| 2026-12-28 | 追加 §16.9：本地模型默认接入（macOS omlx / Windows·Linux Ollama）、模型可读性修复与真实模型首测 |
| 2026-12-28 | 追加 §16.10：模板数据化（JSON + base 派生）、模板参数（朝向/姿态/细节）、define_motif 与回滚、模板自检、模板库目录、参考图矢量化、真实模型画模板实测；修正 §16.8“模板为手写 Rust”的说法 |
| 2026-12-28 | 追加 §16.11：模板快速调整（相对变换 / 关节 / 附属部件 / 实例口令 / 姿态自检）、工程预置目录 `motifs/`、模板预览、快速调整 Prompt 与项目技能 |
| 2026-12-28 | 追加 §16.12：本地模型出模板对照实验（A~E 档）、`through` 关键点几何、派生强制与连接点、自检新增零面积和派生提示、`LocalProvider` 改为查模板库；更正 §16.10-5 “造型能力有限”的结论 |
| 2026-12-28 | 追加 §16.13：标称身高与 true_scale、非等比拉伸/隐藏槽位/人物预置、规格卡数据化与逐点偏差、auto_shade 自动明暗、`bake` 成品目录与过期检测、to_segments 闭合边修复、区域越界容差、critic 只评新对象、override_slot 相对量、真实模型 dv1→dv3 复测 |
| 2026-12-28 | 追加 §16.14：真实模型 dv4~dv7 复测；true_scale 无 h 时取区域内最大可行尺寸、评审扣分字段改名、同类同对象新关系取代旧关系（改变 §16.7 必须先 delete 的约定）、继承姿态跟随派生变换 |
| 2026-12-28 | 版本号统一为 `0.1.0`（仅根 `Cargo.toml` 维护，CLI / MCP 读 `CARGO_PKG_VERSION`）；本文 §1、§14 版本表中的 0.4.0 / v0.6.0 为历史标注，详见 `docs/文档体系与维护规范.md` §7 |
| 2026-12-29 | 追加 §16.15：召回 / 画风 / 几何求解与端口 / 区域锁定与飞轮 / DXF HATCH·DIMENSION / Batch Schema 接到 deliver、compose 与渲染 |
| 2026-12-29 | 追加 §16.16：critic 主修复信号改为意图/比例/接触/规格，规格卡补顺序与鼓包，齿轮/法兰/螺栓按参数重建 |
| 2026-12-29 | 追加 §16.17：人物 hold/lead 姿态，compose lead/hold 关系管附着、缰绳与手部遮挡，真实模型复测 dv8 |

### 16.15 把库函数接到 deliver、构图与渲染

> **日期**：2026-12-29 · **锚定**：`main` / `c276d5d`（工作区 dirty，未提交） · **真源**：`crates/app/src/{flow.rs,serve.rs}`、`crates/commands/src/compose.rs`、`crates/exporters/src/{lib.rs,ir.rs,style.rs,region_edit.rs}`、`crates/providers/src/{lib.rs,schema.rs,prompts.rs}`、`crates/render/src/skia.rs` · 协议见 `docs/LLM交互协议与离线Prompt.md` §14

前三笔提交加入了局部求解、端口装配、画风、模板召回、结构化输出和飞轮导出，但主路径仍走旧摘要、平涂和纯 LINE DXF。本节只接线，不改默认画面。

**1. 模板召回进入规划摘要**：`flow.rs` 的 critic 状态与 MCP `inkforge_generate` 改为 `state_summary_with_recall(intent)`。deliver 本轮真实模型的 SFT 样本已带 `[recall_motifs]: 树林(h=9m,slots=trunk/canopy)`。测试：`critic_state_includes_recalled_motifs_for_the_intent`、`recall_summary_lists_pose_slots_and_height_for_mentioned_motifs`。

**2. 画风只走视觉路径**：`INKFORGE_STYLE=sketch|ink|tech` 时，`exporters::svg` 与 skia `render_rgba` 在 DisplayList 上调用 `apply_style_postprocess`；jitter 覆盖 cubic（模板轮廓）。未设置时指令流与改前一致。DXF / verify 几何通道不套画风。实测：同一法兰+毛驴场景，默认 SVG 16953 字节、sketch 36813 字节；effect/skia PNG 均变化；DXF 字节不变。`examples/test-*.jsonl` 回放 14/14 PNG 与改前基线逐字节一致。

**3. 几何求解与端口装配进入 compose**：新增关系 `concentric` / `center_distance` / `equal_radius` / `tangent` / `center_h` / `center_v` / `symmetric` / `snap`。盒布局之后调用 `exporters::solver::ConstraintGraph`；`snap` 调用 `assembly::snap_part_to_port`。模板可声明 `ports`；法兰盘有 `center`/`bolt_0..7`，六角螺栓有 `shank`/`head`。关系门禁复核端口重合与圆心约束。测试：`compose_concentric_and_snap_use_the_geometric_solver_and_ports`。

**4. 区域划分与飞轮进入 deliver / inspect**：cubic 锚点改为路径包围盒中心（原先恒为原点，模板会被误判到区域外）。deliver 注册背景区后，按 `partition_by_region` 锁定区外对象；本轮锁定 4 个。`inkforge_inspect` 增加 `region_edit`。critic 结束后写 `deliver-sft.jsonl` / `deliver-dpo.jsonl`。测试：`cubic_motif_anchor_uses_path_bbox_not_origin`、`inspect_reports_region_edit_partition`、`flywheel_records_keep_rejected_programs_as_dpo_pairs`。

**5. DXF 主路径导出 HATCH / DIMENSION**：`dxf_from_ir` 对有填充的闭合形调用 `dxf_hatch_rect`，并按对象跨度调用 `dxf_dimension_linear`。不增加 `LINE` 条数（verify 仍数 LINE）。deliver 的 `drawing.dxf` 含 HATCH 39、DIMENSION 9。测试：`dxf_export_emits_hatch_for_fills_and_dimension_for_object_spans`。DXF 字节相对旧主路径会变，PNG 默认回放不变。

**6. Batch Schema 约束构图字段**：`BATCH_JSON_SCHEMA` 写入 `compose.parts`、`relations.rel` 枚举（含新关系）以及 `define_motif.motif`（含 parts/ports）。规划 Prompt 同步列出新关系与 `recalled_motifs`。测试：`schema_constrains_compose_parts_relations_and_define_motif`。

**验证**：`cargo test --workspace --features full` 178 通过；默认与 full 构建零警告；示例回放 14/14 PNG 与 `c276d5d` 基线一致；`inkforge deliver` 完成区域锁定、critic、STEP Pass 与飞轮导出；仓库与 deliver 产物未检出 omlx key。

### 16.16 追加：可行动评判、规格卡路径核对、参数化工程零件

> **日期**：2026-12-29 · **锚定**：`main` / `c276d5d`（工作区 dirty，未提交） · **真源**：`crates/providers/src/{critic.rs,prompts.rs}`、`crates/app/src/flow.rs`、`crates/motifs/src/{def.rs,lib.rs}` · 协议见 `docs/LLM交互协议与离线Prompt.md` §15 · 本节只追加落地结论，不改写 §16.13-9 当时对规格卡与 auto_shade 的判断

批准范围是先改评判，再做规格卡和参数化 CAD。auto_shade 的体积明暗、矢量化按部位分槽仍未做。

**1. critic 主分数改为模型改得动的信号**：`repair_score` = `1.2·intent_miss + scale_miss + contact_miss + 0.8·spec_miss + 0.5·(1−aesthetic) + gates + 0.15·grid`。意图看本轮新对象是否画出意图点名的模板；比例看有标称身高的新对象是否按真实身高成比；接触取 `1 − grounding`；规格/自检看模板自检与规格卡 notes。网格亮度差只乘 0.15。证据串增加 `intent/scale/contact/spec/grid`。`LocalCritic` 在 advice 为空时不再要求去修最差网格单元。评审 Prompt 把网格误差标成辅证。测试：`repair_score_prefers_actionable_misses_over_grid_error`、`local_critic_prefers_aesthetic_advice`。本轮 `deliver` 实测：best score=0.01628 @rev7；有一轮因 `duplicate_iou` 得 3.17276 被丢弃；保留轮的评审明确把 intent/scale/contact/spec 当主项、网格当辅证。

**2. 规格卡补顺序和点间鼓包**：关键点都落在轮廓上之后，`spec_path_misses` 再查沿轮廓顺序，以及相邻关键点之间轮廓是否鼓出两端包围盒（阈值 `max(2·tol, 0.04)`）。逆序与驼峰之间额外鼓包会进入 lint / deliver 回灌。测试：`spec_card_is_data_and_lint_reports_each_keypoint_deviation`。既有合格骆驼规格卡仍通过。

**3. 齿轮 / 法兰盘 / 六角螺栓按 label 参数重建**：`齿数=` 重画齿廓，`孔数=` 重布螺栓孔并同步 `bolt_0..bolt_{n-1}` 端口，`孔径=` 改中心孔，`规格=M12` 加粗螺杆。参数在 `unit_parts` / `ports_of` 按实例生效，不进按模板名缓存的 `Resolved`。不写参数时齿廓仍是 32 点默认图标，法兰仍 8 孔。测试：`cad_motifs_rebuild_from_label_params_and_keep_default_icon`；默认法兰+螺栓 snap 测试仍通过。

**仍未纳入本轮**：auto_shade 仍是几何月牙；矢量化槽位仍按颜色命名。救生艇 480×320 的 WCAG 3.99 仍是已知小尺寸门禁，本轮回放该条 verify 仍 `consistent:false`。

**验证**：`cargo test --workspace --features full` 180 通过；默认与 full 构建零警告；示例回放 14/14 PNG 与改前基线逐字节一致；`inkforge deliver` 区域外锁定 4 个对象、STEP Pass、飞轮 3 条；仓库与 deliver 产物未检出 omlx key。

### 16.17 追加：持物与牵绳姿态、手对缰绳的附着与遮挡

> **日期**：2026-12-29 · **锚定**：`main` / `c276d5d`（工作区 dirty，未提交） · **真源**：`crates/motifs/assets/{person.json,donkey.json}`、`crates/motifs/src/{def.rs,tether.rs}`、`crates/kernels/src/layout.rs`、`crates/commands/src/{compose.rs,lib.rs}`、`crates/exporters/src/{ir.rs,aesthetics.rs}`、`crates/evidence/src/lib.rs`、`crates/providers/src/{lib.rs,prompts.rs,schema.rs}`、`crates/app/src/flow.rs` · 协议见 `docs/LLM交互协议与离线Prompt.md` §16

**1. 姿态**：阿里巴巴新增 `hold`（屈肘持物）与 `lead`（伸手牵绳），拳头带指缝，五官朝伸手一侧偏。正面人物只有摆出这两种姿态时才响应 `facing`。握持姿态总在其他姿态之后应用，`lead+walk` 不会把手甩开；模板自带且碰着这只手的持物（刀、矛）跟手移动，拄地长杆只横移。毛驴新增 `bridle`：笼头带加 `rein_ring`，挂在 `head` 上，先于其他姿态应用，派生变换和低头、回头都会带着它走。派生层把手臂转开或换掉头形时不继承对应姿态，`motifs/成品/` 已重新烘焙。

**2. 锚点**：`grip_anchor` / `tether_anchor` 从实例变换后的几何现算，取手心和 `rein_ring`；没有笼头的模板退到头的前下方或轮廓前侧。

**3. compose 关系 `lead` / `hold`**：`a` 是持有者，`b` 是目标。求解前引擎给 a 加上姿态、去掉冲突的 `raise`、收起该手自带的持物；lead 再给 b 戴笼头并让双方相向。同一对对象的 `left_of` / `right_of` 只决定左右，b 从 `distribute` 中移出。`kernels::layout` 新增 `Reach`，把两锚点的水平间距约束成 a 身高的倍数：求解取 0.24，冲突时放宽到 0.06–0.6，复核按此区间。两个角色的落地方式不冲突时脚底对齐。hold 是 b 的 `at` 点贴到拳心。定下来的 `hand`、`side`、`at`、`occlusion`、`ground` 写回持久关系，relayout 沿用。重新声明已有对象时，只要牵涉握持关系就同步更新 z_order。

**4. 缰绳与遮挡**：缰绳不是独立对象。DisplayList 和证据光栅按持久关系从两端锚点生成，对象一动它就跟着动，删除关系即消失。`occlusion`：`behind` 为 b 在 a 身后、绳头压在拳下（lead 默认）；`grip` 为 b 在身体前、拳心提到 b 与绳之上（hold 默认）；`front` 为 b 整个在前。同批显式 `front` 优先。视觉评估对被拿着的物体免查接地，对相连的一对免查相切。

**5. 意图动词成为可查事实**：`lead_intent` 从“X 牵着 Y”“Y 被 X 牵着”认出双方。本地 provider 直接写 lead；deliver 发现没牵上时 intent 加 0.5，并把补救写法放在 advice 第一条。测试：`grip_poses_reach_out_toward_the_facing_side`、`carried_prop_follows_the_hand_in_grip_poses`、`compose_lead_turns_both_sides_and_keeps_the_rein_within_reach`、`compose_lead_honours_explicit_front_and_rejects_handless_holder`、`compose_hold_attaches_the_prop_to_the_hand`、`rein_is_drawn_between_anchors_and_tucked_under_the_fist`、`lead_verb_in_intent_is_a_checkable_fact`。

**6. 真实模型复测 dv8**：原句“在背景区画阿里巴巴牵着一匹马，旁边站着一头骆驼，人和动物都站在地面上，按真实身高比例”，omlx `Qwen3.8-27B`。第一轮模型就写了 `lead(a=阿里巴巴, b=马, side=right)`，四项主信号为 0，aesthetic 0.978，score 0.0280 并保留。第二轮补了地面矩形、没被保留，第三轮空批次。回放图 `output/exp-real-model-dv8.png`：人伸手握住绳，绳连到马的笼头环，马头朝人。

**仍有限制**：人物身体仍是正面画法，没有侧面行走；同一人第二条握持关系用垂下的另一只手；`scene_json` 本来就不归档关系，从它看不到缰绳；hold 的精确附着会拒绝挪动握持手臂锚点的微调；“拿着”类动词尚未计入 intent。

**验证**：`cargo test --workspace --features full` 187 通过，零警告；示例回放 14/14 PNG 与基线逐字节一致；仓库与 deliver 产物未检出 omlx key。

### 16.18 追加：人物骨架、动作库、互动关系、外观与道具

> **日期**：2026-12-29 · **锚定**：`main` / `c276d5d`（工作区 dirty，未提交） · **真源**：`crates/motifs/src/{rig.rs,def.rs,tether.rs,trace.rs}`、`crates/motifs/assets/prop_*.json`、`crates/commands/src/{act.rs,compose.rs}`、`crates/exporters/src/{ir.rs,aesthetics.rs,lib.rs}`、`crates/providers/src/{lib.rs,prompts.rs,schema.rs}`、`crates/app/src/{flow.rs,library.rs}` · 协议见 `docs/LLM交互协议与离线Prompt.md` §17

§16.17 末尾列出的限制在本节处理。

**1. 骨架（`rig.rs`）**：从正面模板量出比例、服装色、帽子胡子、配饰和手持物，按视角（front / three_quarter / side / back）和关节角度重画整个人。肢体分上臂、前臂、大腿、小腿，另有腰、胯、颈。判定只看几何和数据，烘焙后的成品同样可用。只改表情、脸型、手型时保留原身；不写新参数时绘制路径不变。

**2. 动作**：跑、坐、跪、蹲、弯腰、躺、打斗、双手抱、扛、骑、靠、伸手、指向、拥抱、回头、回头牵，hold / lead 可叠加。`posed_height` 按站立比例折算当前姿态的可见高度，`true_scale`、`preview --true-scale` 和 `scale_miss` 都用它。

**3. 握持补全**：第二条握持关系给另一只手加 `hold_l` / `lead_l`。手臂被派生转开的人物（指路人）改走骨架，左右都能牵。b 也是人时 lead 变成牵手：两边摆 `reach`，二分臂角让两手在同一地面上等高，不画缰绳。带 `grip` 端口的道具按端口握、朝外、没给尺寸时按真实比例。`override_slot` 相对微调后，手里的东西和互动中的人物自动重排。

**4. 互动关系（`act.rs`）**：ride、sit_on、lean_on、in、face、look_at、point_at、give、hug、chase、confront。求解前写入姿态和朝向，去掉与之冲突的 on、对齐和次序；a 原来踩的地面转给承托物。未定尺寸的一方跟随另一方的真实比例（`auto_scale`）。骑乘把远侧腿臂画到坐骑身后并补缰绳；拥抱时对方的手臂盖到身前；船舷挡住下身。`in` 的泛称“船”在载人时改用木船，明写“船体”等仍是工程线稿。give 带 `item` 时展开成两条 hold。视觉评估对被托着的人免查接地，对互动双方免查相切。

**5. 外观与素材**：表情、脸型、发型、胡须、帽子、服装、体型（含驼背老人）、手型；`crowd=N` + `seed` 生成各不相同的人群。模板可用 `"figure":{…}` 固定外观，新增预置国王、骑士、村民、少女、游侠。内置道具 8 件（油灯、长剑、斧头、柴捆、钱袋、手杖、火把、盾牌）和木凳、木桌、木船，内置模板共 37 个。

**6. 自定义与矢量化**：模板写 `"rig":"human"`，缺槽位时按轮廓估计比例。`inkforge vectorize --human`（MCP `human:true` 或 `class:"human"`）按人体结构切出头、躯干、四肢并绑定骨架。

**7. 意图与归档**：`act_intents` 识别拿着、骑着、坐在、递给、拥抱、追赶、对峙、指向等说法，本地 provider 直接落实；deliver 对缺失的互动（look_at 除外）同样计入 intent。有持久关系时 `scene_json` 输出 `relations` 以及语义对象的 name、label、bbox。

**仍有限制**：骨架人物是程序化重画，细节少于手绘原身，原模板里形状特殊的配饰只能近似；分节身体以两段为单位，没有透视缩短。同一人群共用一套调色板。两人身高悬殊到臂角无解时两手仍相接，但一方脚会离地。自定义角色的四肢识别要显式开启。本轮没有做真实模型复测。

**验证**：`crates/motifs/tests/figure.rs` 与 `act_tests` 等新增测试；`cargo test --workspace --features full` 199 通过，零警告；示例回放 14/14 PNG 与基线逐字节一致；`motifs/成品/` 已重新烘焙。

### 16.19 追加：草图底稿驱动生成

> **日期**：2026-12-29 · **锚定**：`main` / `505e0b205f6e`（工作区 dirty，未提交） · **真源**：`crates/draft/`、`crates/geom-snap/src/fit.rs`、`crates/grouping/src/cluster.rs`、`crates/commands/src/compose.rs`、`crates/providers/src/refine_prompt.rs`、`crates/app/src/{refine.rs,serve.rs}` · 详见 [`草图底稿驱动生成设计.md`](草图底稿驱动生成设计.md)，协议见 `docs/LLM交互协议与离线Prompt.md` §18

接通 §1.1 主线：手绘 → 带编号的草图底稿 → 模型解释单 → `compose` 批次 → 偏离检查。同一张底稿可混用 `keep`、`place`、`trace`、`guide`、`ignore`。

- 新增 crate `draft`（依赖 `ink-core`、`geom-snap`、`grouping`、`kernels`、`motifs`、`commands`），负责底稿、候选关系、编译、约束、偏离检查和本地解释。
- `geom-snap::fit` 与 `grouping::cluster` 是新增的识别和空间分组，旧 `classify`、`sketch` 不变。
- `compose` 部件可选携带原样几何、来源笔画、替代关系和来源标记。
- 新入口：CLI `draft`、`refine`、`prompt refine`；MCP `inkforge_draft`、`inkforge_refine`。

**验证**：`cargo test --workspace --features full` 249 通过；已有示例 14/14 PNG 逐字节一致；三个样例经本地真实模型各一轮通过。真人笔迹集尚未收集。数据见专题文档 §9.2。

### 16.20 追加：草图链路遗留项

> **日期**：2026-12-29 · **锚定**：`inkforge` `main` / `505e0b205f6e`（dirty） · **真源**：`crates/geom-snap/src/fit.rs`、`crates/draft/src/{numbers,terrain}.rs`、`examples/human/quickdraw.json` · 详见 [`草图底稿驱动生成设计.md`](草图底稿驱动生成设计.md) §10

补上 §16.19 所缺的真人笔迹评测（Quick, Draw! 75 份），识别率 61% → 72%，直线、圆、三角形、方形四类 85%。画出轮廓的地形由引擎兜底改为描形；意图里的汉字数字和全角数字可触发尺寸免查；矩形边之间支持等长。`cargo test --workspace --features full` 258 通过。

### 16.21 追加：本地画布服务

> **日期**：2026-12-29 · **锚定**：`inkforge` `main` / `505e0b205f6e`（dirty） · **真源**：`crates/app/src/{studio.rs,studio.html}` · 详见 [`草图底稿驱动生成设计.md`](草图底稿驱动生成设计.md) §11

`inkforge studio` 用标准库起一个仅本机可访问的 HTTP 服务，把绘画、标注、生成、对照放在同一页面，结果按次存档。`cargo test --workspace --features full` 260 通过。

### 16.22 追加：照片转模板素材

> **日期**：2026-12-29 · **锚定**：`inkforge` `main` / `505e0b205f6e`（dirty） · **真源**：`crates/motifs/src/photo.rs`、`crates/app/src/{photo.rs,cutout.swift,studio_photo.js}` · 详见 [`草图底稿驱动生成设计.md`](草图底稿驱动生成设计.md) §12

画布里可拍照或选图，经 macOS Vision 抠主体、去纹理、弱化光照后存成普通模板，再放进画面翻转、旋转、换色。`cargo test --workspace --features full` 264 通过。

### 16.23 追加：参数化零件工作台

> **日期**：2026-12-29 · **锚定**：`inkforge` `main` / `505e0b205f6e`（dirty） · **真源**：`crates/partcad/`、`crates/app/src/{part.rs,part.html,part.js}` · 详见 [`参数化零件工作台设计.md`](参数化零件工作台设计.md) §10

从照片或草图生成板件、回转件和支架的参数化模型，本地模型提补全和修改建议，确认后导出 STL。新 crate `partcad` 用分层加缝合生成封闭网格。`cargo test --workspace --features full` 285 通过。

### 16.24 追加：六面照片建模

> **日期**：2026-12-29 · **锚定**：`inkforge` `main` / `505e0b205f6e`（dirty） · **真源**：`crates/partcad/src/views.rs`、`crates/app/src/{part.rs,part-views.js}` · 详见 [`参数化零件工作台设计.md`](参数化零件工作台设计.md) §11

独立页面 `/views` 引导用户按角度上传照片，以同一枚硬币定比例，合成板件、回转件或支架；板件新增横孔。`cargo test --workspace --features full` 294 通过。

### 16.25 追加：模型速览与项目技能

> **日期**：2026-12-29 · **锚定**：`inkforge` `main` / `505e0b205f6e`（dirty） · **真源**：`LLM_Context.md`、`AGENTS.md`、`.cursor/skills/inkforge-partcad/SKILL.md`

其他模型先读仓库根目录的 `LLM_Context.md`。本仓库编码约定在 `AGENTS.md`。六面照片与零件工作台的操作细节在项目技能 `inkforge-partcad`；模板口令仍用已有的 `inkforge-motif-tuning`。本轮 `cargo test --workspace --offline --features full` 294 通过。
