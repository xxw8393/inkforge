# InkForge 模型速览

> **用途**：给其他模型快速建立项目上下文。人读入口是 `README.md`。
> **日期**：2026-12-29
> **锚定**：`inkforge` @ `main` / `505e0b205f6e`（dirty，草图、画布、照片、零件相关改动未提交）
> **版本**：0.1.0 · 协议 `inkforge-ir-v2`
> **原则**：模型产程序，内核做执行，IR 做契约，报告做证伪。

先读本文件，再按任务打开对应设计文档。数字、阈值、Prompt 正文以代码为准。

## 1. 项目是什么

可控的 AI 辅助绘图引擎。大模型只写程序（命令批次、构图关系、模板差异、草图解释单、零件修改操作）。几何、约束、渲染、校验由确定性 Rust 内核完成。同一份文档可无损出 Canvas / PNG / SVG / DXF；结构件可出 STEP / STL / OBJ。

三条用户主线：

| 主线 | 做什么 | 入口 |
|---|---|---|
| 二维绘制 | 草图、关系构图、语义模板、质量门禁 | CLI / MCP / `inkforge studio` 的 `/` |
| 零件工作台 | 单张照片或草图 → 参数化打印件 | `/part`、`inkforge part` |
| 六面照片建模 | 按角度上传带硬币的照片，合成同一零件 | 独立页 `/views` |

仓库在 `/Users/xuxingwang/AI/inkforge`。上级 `AI/AGENTS.md` 管的是游戏引擎，不覆盖本项目。

## 2. 必须遵守

- 规则进 Rust 内核，网页只做渲染、输入换算和表现。
- 模型输出程序，内核执行；几何坐标由引擎计算。
- 核心 crate 零第三方依赖。JSON 用 `ink_core::json::J`，不要另引 serde。
- 离线回放要逐字节可复现。改渲染或模板时，用空用户库和空预置目录回放 `examples/test-*.jsonl`。
- 不把 `~/.omlx/settings.json` 里的 API key 写入仓库、日志或文档。
- 文档：专题设计稿冻结后只追加；修订写文末。代码与文档冲突时以代码为准。
- 改行为先写失败测试。验收跑 `cargo test --workspace --offline --features full`。
- 用户没要求就不要 `git commit`。

## 3. crate 地图

| crate | 职责 |
|---|---|
| `ink-core` | 笔迹、`Document`、图层、贝塞尔、JSON |
| `commands` | 命令批次、契约、`compose` / `relayout` |
| `kernels` | 参数表达式、草图约束、特征树、构图求解 |
| `motifs` | 语义模板、派生、姿态、口令、矢量化、照片素材 |
| `geom-snap` / `grouping` / `recognizers` | 规整、分组、识别 |
| `draft` | 草图底稿、解释单、偏离检查、本地解释 |
| `partcad` | 打印零件：分层实体、识别、校验、六面合一 |
| `mesh3d` | 挤出、放样、STEP、STL |
| `exporters` / `render` / `evidence` | 导出、硬门禁、光栅与回看 |
| `providers` | omlx / Ollama / 离线，Prompt 版本化 |
| `app`（二进制 `inkforge`） | CLI、MCP、studio、part |

真源目录：`crates/partcad/src/` 零件内核，`crates/app/src/{studio,part,part.html,part.js,part-views.js}` 页面与接口。

## 4. 怎么跑

需要 Rust stable。

```bash
cargo build -p inkforge --features full
cargo test --workspace --offline --features full
./target/debug/inkforge help
./target/debug/inkforge studio --no-open          # 默认 8737，仅本机
./target/debug/inkforge part FILE --size 100 --out 零件.stl
```

页面：`/` 画布，`/part` 做零件，`/views` 六面建模。studio 只听 `127.0.0.1`。

本地模型：macOS 用 omlx（运行时读 `~/.omlx/settings.json`）；其他系统用 Ollama。可用 `INKFORGE_ENDPOINT` / `INKFORGE_MODEL` / `INKFORGE_API_KEY` / `INKFORGE_TIMEOUT` 覆盖。服务不可用时降级到确定性实现。

## 5. 二维契约

协议版本在 `crates/providers/src/prompts.rs` 的 `PROMPT_VERSION`（当前 `inkforge-ir-v2`）。模型输出命令批次或解释单，不输出像素。

- 草图链路：笔迹 → `draft` 编号 → 模型写解释单 → 内核落图并检查偏离。解释单：`place` 放模板，`keep` 保留工程几何，`trace` 沿笔迹描形。详见 `docs/草图底稿驱动生成设计.md`。
- 构图：声明 `on` / `right_of` / `true_scale` 等关系，不写绝对坐标。冲突整批拒绝。
- 模板：0..1 坐标，y=1 落地。四足和人物从已有模板派生。调模板用项目技能 `.cursor/skills/inkforge-motif-tuning/SKILL.md`。
- 硬门禁 6 项，视觉评估 10 项。结果写入报告，驱动 critic 循环。

## 6. 零件与六面

零件以 `part.json` 为准，单位毫米和度。类别：`plate` 板件、`turned` 回转件、`bracket` 支架。特征：`hole` `slot` `cut` `boss` `groove` `rib`，板件另有横孔 `cross`（`on`=`front|back|left|right`，`x` 正对该面从左端量，`z` 离底）。

实体内核是整数平面布置加按 z 分层拉伸，见 `partcad::solid`。模型只输出 `set` / `add` / `del`，由 `partcad::ops` 校验。提示词真源是 `crates/app/src/part.rs` 的 `SYS`，与 `inkforge-ir-v2` 无关。

六面合一真源：`crates/partcad/src/views.rs`。物体坐标 X 向右、Y 向后、Z 向上。各视图图像右方和上方：

```
top (+X,+Y)  bottom (-X,+Y)  front (+X,+Z)
back (-X,+Z) left (-Y,+Z)    right (+Y,+Z)
```

流程：`/views` 按前、后、左、右、上、底逐格上传 → 每张用同一枚圆形参照物（默认一元硬币 25 mm）定比例 → `look` 找硬币、轮廓和表面痕迹 → `fuse` 合成零件 → 进入原编辑界面。建议六张，最少两个不同方向。`assist` 带 `multi:true` 时附图是各面拼图。

接口见 `docs/LLM交互协议与离线Prompt.md` §19。设计与限制见 `docs/参数化零件工作台设计.md` §10–§11。六面操作细节见技能 `.cursor/skills/inkforge-partcad/SKILL.md`。

当前限制：六面合成只在合成图上验收过，还没有真实机械件六面照片；不做透视校正；侧面斜面按台阶近似；回转件不支持径向孔。

## 7. 文档地图

| 文档 | 定位 |
|---|---|
| `README.md` | 人读入口：能做什么、怎么跑 |
| `LLM_Context.md` | 本文件，给模型的总览 |
| `AGENTS.md` | 本仓库编码约定 |
| `CHANGELOG.md` | 按时间的变更摘要 |
| `docs/InkForge技术设计文档.md` | 架构与契约规范，只追加 |
| `docs/草图底稿驱动生成设计.md` | 草图、画布、照片素材 |
| `docs/参数化零件工作台设计.md` | 零件工作台与六面建模 |
| `docs/LLM交互协议与离线Prompt.md` | 协议摘要；真源在代码 |
| `docs/文档体系与维护规范.md` | 哪份文档管什么、改代码回写哪里 |

## 8. 接到任务时

1. 读本文件和 `AGENTS.md`。
2. 判断任务属于二维、零件还是六面，打开对应设计文档和 crate。
3. 先对照现有测试，再改内核，最后才动页面。
4. 跑全量测试；改了渲染或模板再做回放。
5. 设计落地后在专题文档文末追加，并更新 `CHANGELOG.md`。
