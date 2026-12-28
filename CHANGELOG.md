# 变更记录

按时间倒序。每条的设计细节、实验数据和验证结果见 [`docs/InkForge技术设计文档.md`](docs/InkForge技术设计文档.md) 对应章节，协议变化见 [`docs/LLM交互协议与离线Prompt.md`](docs/LLM交互协议与离线Prompt.md)。

版本号只在根 `Cargo.toml` 维护（当前 `0.1.0`），CLI 帮助和 MCP `serverInfo` 都从这里读取。早期 README / 报告里出现的 v0.4.0、v0.5、v0.6.0 是历史标注，不是发布版本。

## 0.1.0（`main`，2026-12-28，未打 tag）

### 关系构图（§16.1~16.7）

- `kernels::layout`：部件包围盒 + 线性关系的 KKT 有效集求解器；冲突按关系 tag 列出，欠约束分量逐个回报，欠约束时优先平移、不拉伸。
- `compose` 命令：部件 + 关系（on / left_of / right_of / above / below / align / same / ratio / set / range / attach / inside / center_in / aspect / distribute / front / true_scale），同一原子批次落地、可撤销。关系作用于实际画出的范围。
- 关系持久化与关系闸：每个批次结束时复核全部关系，破坏接地、对齐等关系的编辑整批拒绝（`RelationBroken`）；`relation` 解除关系，`relayout` 按持久关系重新求解。
- critic 循环执行模型的真实程序，被契约拒绝的程序回灌下一轮。
- Prompt 协议升级为 `inkforge-ir-v2`（op 8 `compose`、op 9 `relation`、op 10 `relayout`）。

### 语义模板与视觉评估（§16.8~16.12）

- 模板 v2：部件按色调角色上色，调色板随模板走；显式 `paint` 只覆盖主色。
- 视觉评估器 `exporters::aesthetics`：10 项确定性打分，并给出点名部件的修改建议，计入 critic 评分。
- 模板改为 JSON 数据（`crates/motifs/assets/`），支持 `base` 派生、实例参数（朝向 / 姿态 / 细节）、`define_motif` 现场画模板、结构自检、参考图矢量化。
- 快速调整口令（相对旋转、缩放、换色、关节、附属部件）与工程预置目录 `motifs/`；`inkforge preview` / `inkforge_motif_preview`。
- `through` 关键点几何（引擎拟合曲线），四足动物和人物强制派生；离线降级改为查模板库。

### 真实比例、外貌变化与模板质量（§16.13~16.14）

- 标称身高 `height` 与 `true_scale` 关系；组内都没写 h 时，引擎取所在区域内能放下的最大尺寸。
- 非等比 `stretch`、`隐藏=` 槽位、`胖瘦=` / `高矮=` / `身高=` 口令；人物预置胖商人、高个卫兵、孩子、女子；马、骆驼按体型派生。
- 规格卡数据化（`"spec"`），自检逐点报告偏差；`auto_shade` 为平涂模板自动补暗部和高光。
- `inkforge bake` 生成 `motifs/成品/`（独立 JSON + 缩略图 + 同比例总览），测试检查成品没有过期。
- 构图层：critic 只评本次新建的对象，区域底边算地面，区域越界容忍求解残差；`override_slot` 支持相对量；同类同对象的新关系取代旧关系。
- 继承来的姿态跟随派生变换（马、骆驼走路时腿同样拉长）；人物新增 `walk` 姿态（鞋新增 `foot_l` / `foot_r` 槽位）。
- 评审证据把扣分写成 `gates=全部通过(扣分0)`，避免评审模型把 0 读成不及格。

### 本地模型

- macOS 默认连 omlx（端口和 key 运行时从 `~/.omlx/settings.json` 读取），Windows / Linux 默认连 Ollama；模型名自动发现，不可用时降级到本地确定性实现。

## 早期（提交 `303d13f`，当时 README 标为 v0.6.0）

- GB/T 风格第一角法工程四视图（`exporters::drawing`）：双层图框 + 分区刻度、统一比例（长对正、高平齐、宽相等 + 45° 斜线辅助）、延伸界线 + 实心箭头 + 白底避让、中心点划线、投影符号标题栏。
- 水密双壳 3D 放样船壳（`mesh3d::loft`）：从侧视舷弧 / 龙骨 + 俯视船宽 + U 型横剖面放样，重建壁厚 8 mm 的封闭 2-流形实体（V=546, F=1088, χ=2），导出 AP203 `STEP`（回读 Pass，相对误差 2.70e-9）/ `STL` / `OBJ` 与正交 orbit 视图；修复 `mesh3d::orbit` Z-up 相机 up 向量反向。
- 布局与标注稳定性（`exporters::layout`）：`obstacles()` 跳过标注层容器，锁定落在填充衬底 / 印章 / 牌匾内的文字。
- 素描 / 风格化矢量 IR 实测：结构素描、简笔画、水墨写意、油画风格化，零降级、100% 可编辑 SVG / DXF。
- 边界：连续石墨揉抹、真实纸纤维、油彩凹凸与照片级纹理不属于程序化矢量 IR，必须挂载标记 `ModelGuess` 的 `RasterLayer`，不进 `STEP` / `DXF`，可一键剥离。
