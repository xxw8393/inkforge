# InkForge

可控的 AI 辅助绘图引擎。大模型只负责写“程序”（命令批次、构图关系、模板差异），几何、约束求解、渲染和校验全部由确定性的 Rust 内核完成。同一份文档可以无损输出 Canvas / tiny-skia PNG / resvg SVG / DXF，结构件还能导出 `STEP` / `STL` / `OBJ`。

> 核心原则：**模型产程序，内核做执行，IR 做契约，报告做证伪。**
> 比例不一、悬空、穿模、遮挡错误、文字碰撞、降级损耗都要被显式拦截，而不是靠人眼猜。

![关系构图场景](output/effect-compose-scene.png)

## 能做什么

- **草图驱动**：先画草图定下位置、大小和轮廓，模型只说明每部分是什么、怎么处理，内核落图并检查成品没有偏离草图。
- **关系构图**：模型只声明“人站在地上、马在人右边、按真实身高成比例”，内核求解坐标。冲突整批拒绝并点名冲突的关系，落地后的关系持久保存，后续编辑破坏关系会被拦下。
- **语义模板**：人物、动物、道具都是 0..1 坐标下的 JSON 模板，可以派生、带姿态、按一行口令调整，也可以由模型现场画、由参考图矢量化。
- **质量闭环**：6 项硬门禁（降级、种子泄漏、文字碰撞、重复、等比畸变、WCAG 对比度）加 10 项视觉评估，结果回灌给评审模型，驱动 critic 循环。
- **离线优先**：没有模型时降级到本地确定性实现；Prompt 版本化，离线回放逐字节可复现。
- **工程交付**：GB/T 第一角法四视图、水密放样船壳、AP203 STEP 写出与回读校验。

## 快速开始

需要 Rust stable。核心 crate 零第三方依赖；`--features full` 打开 tiny-skia / resvg 后端和矢量化。

```bash
cargo build -p inkforge --features full

# 跑一个示例场景（MCP stdio 会话回放），产物写到 output/
INKFORGE_OUT=output ./target/debug/inkforge serve < examples/test-compose-scene.jsonl

# 预览模板与姿态
./target/debug/inkforge preview "毛驴(pose=look_back)" "马(pose=walk)" "阿里巴巴(pose=walk)" --name try

# 让本地模型按意图画图（critic 循环 + 报告 + 工程图）
INKFORGE_INTENT="在背景区画阿里巴巴牵着一匹马，旁边站着一头骆驼，按真实身高比例" ./target/debug/inkforge deliver
```

`inkforge help` 列出全部子命令；作为 MCP 服务时运行 `inkforge serve`，工具包括 `inkforge_apply` / `inkforge_render` / `inkforge_inspect` / `inkforge_verify` / `inkforge_motifs` / `inkforge_motif_preview` / `inkforge_vectorize` / `inkforge_deliver` / `inkforge_draft` / `inkforge_refine` 等。

给其他模型或新会话的项目总览见 [LLM_Context.md](LLM_Context.md)，编码约定见 [AGENTS.md](AGENTS.md)。

### 接本地模型

| 平台 | 默认后端 | 说明 |
|---|---|---|
| macOS | omlx | 端口和 API key 运行时从 `~/.omlx/settings.json` 读取，不写入仓库 |
| Windows / Linux | Ollama `127.0.0.1:11434` | 模型名通过 `/v1/models` 自动发现 |

可用 `INKFORGE_ENDPOINT` / `INKFORGE_MODEL` / `INKFORGE_API_KEY` / `INKFORGE_TIMEOUT` 覆盖。服务不可用时自动降级，`deliver` 报告会写明实际用的后端，每轮模型程序（含被拒绝的）写入 `output/deliver-programs.txt`。

## 草图驱动生成

运行 `./target/debug/inkforge studio` 打开本地画布，画完填一句意图即可生成，点选某一部分可以指定它是什么。生成过程中可以取消；下载的 PNG 与该次结果目录里的 `refined.png` 相同。每次结果连同笔迹存在 `output/studio/`。“从照片创建素材”会把照片里的物体抠出并存成模板（`~/.inkforge/motifs/`），之后可反复放进画面并翻转、旋转、换色，也可以改名或删除。智能抠图需要 macOS 14 以上和 Xcode 命令行工具，其他环境按纯色背景处理。

画布顶栏的“做零件”从照片或草图生成可打印的零件，尺寸可调，本地模型帮忙补全，导出的 STL 存在 `output/parts/`。刷新后仍可叠加刚才的原图；自己存的模板可以改名或删除。也可以用 `./target/debug/inkforge part 草图.json --size 100 --out 零件.stl`。

有多面照片时点画布顶栏的“六面建模”，打开独立页 `/views`。按前、后、左、右、上、底逐格上传，每张正对，旁边放同一枚圆形参照物（默认一元硬币，25 毫米）。建议六张，最少两个不同方向。刷新后已上传的照片还在。合成后进入零件编辑界面，可改参数并导出 STL。拍摄与合成限制见[参数化零件工作台设计](docs/参数化零件工作台设计.md) §11；改这条链路见技能 [inkforge-partcad](.cursor/skills/inkforge-partcad/SKILL.md)。

也可以在命令行分步执行：

```bash
./target/debug/inkforge canvas                      # 生成手绘画布，画完导出 ink.json
./target/debug/inkforge draft ink.json              # 看分组编号 g1… 和图元编号 p1…
./target/debug/inkforge refine ink.json --intent "阿里巴巴站在钢平台上，指着右边的宝箱" \
  --label g1=阿里巴巴 --label g2=keep:平台          # --label 可选，钉死某一部分
# 样例回放，不调用模型
./target/debug/inkforge refine examples/draft/plate.ink.json --plan examples/draft/plate.plan.json
```

模型输出解释单：角色和道具用 `place` 放模板，工程几何用 `keep` 保留并加约束和尺寸，山河地形用 `trace` 沿笔迹描形（想用地形模板就加 `--label g4=大山`）。产物 `refined.svg/.png/.dxf`、`plan.json` 和 `refine-report.txt` 写在输出目录。加 `--offline` 或模型不可用时由本地解释器处理。完整写法见 `inkforge prompt refine` 和[设计文档](docs/草图底稿驱动生成设计.md)。

![草图驱动的混合场景](output/exp-refine-platform.png)

## 关系构图

模型输出的是关系，不是坐标：

```json
{"op":"compose","region":"背景区","parts":[
   {"name":"阿里巴巴","shape":"motif","label":"阿里巴巴(pose=walk)"},
   {"name":"马","shape":"motif","label":"马(pose=walk)"},
   {"name":"骆驼","shape":"motif","label":"骆驼"}],
 "relations":[
   {"rel":"true_scale","items":["阿里巴巴","马","骆驼"]},
   {"rel":"on","a":"阿里巴巴","b":"背景区"},{"rel":"on","a":"马","b":"背景区"},{"rel":"on","a":"骆驼","b":"背景区"},
   {"rel":"right_of","a":"马","b":"阿里巴巴","min_gap":20},{"rel":"right_of","a":"骆驼","b":"马","min_gap":20}]}
```

- 关系作用于实际画出的范围；等比模板自带宽高比。`on(区域)` 表示站在区域底边上。
- `true_scale` 按模板的标称身高（米）定比例；组里都没写 `h` 时，引擎取区域内仍满足全部关系的最大尺寸。
- 改图用 `relayout`：同类同对象的新关系（同一属性的 set、同一对对象的左右或上下顺序）自动取代旧关系，其余关系继续受保护。

![真实模型产出的构图](output/exp-real-model-dv7.png)

## 语义模板

模板是 JSON：内置模板在 `crates/motifs/assets/`，工程预置在 `motifs/`，用户模板在 `~/.inkforge/motifs/`（`INKFORGE_MOTIF_DIR` 可改），启动时按这个顺序加载，不用重新编译。

**一行口令调整**，不必重画：

```
毛驴(pose=walk+head_down, 颜色=棕)         边走边低头，换棕色
毛驴(head.rotate=-25, tail.rotate=20)     抬头、翘尾（眼耳跟着头转）
阿里巴巴(arm_r+hand_r.rotate=-70, mirror)  指路，并整体镜像
阿里巴巴(胖瘦=1.3, 身高=1.6, 隐藏=beard)    外貌变化
宝箱(rotate=15, scale=0.7)                倾斜并缩小，自动重新落地
```

**派生**：只写和 base 的差异。马 = 毛驴 + 腿以地面为支点拉长 + 躯干上移 + 小耳朵：

```json
{"name":"马","base":"毛驴","height":2.25,
 "transform":{"leg_hind_far+leg_fore_far+leg_hind+leg_fore":{"stretch":[1,1.22],"pivot":[0.5,0.975]},
              "tail+body+neck+mane+head+saddle":{"move":[0,-0.087]},"ears":{"scale":0.72}}}
```

派生在注册时确定性展开，不调用模型；继承来的姿态也会跟着派生变换走。`inkforge bake` 把每个预置展开成独立 JSON 和缩略图，放在 `motifs/成品/`，测试会检查成品没有过期。

![同比例](motifs/成品/同比例.png)

![走路姿态](output/effect-quadruped-walk.png)

![人物走路](output/effect-person-walk.png)

**模型画新模板**：轮廓写成 `through` 关键点，由引擎拟合曲线；四足动物和人物一律从已有模板派生。意图里给出规格卡时，自检会逐点报告偏差；模型只画平涂时自动补暗部和高光。没有模板的对象先画成虚线占位并提示。调模板的完整口令和流程见项目技能 [`.cursor/skills/inkforge-motif-tuning/SKILL.md`](.cursor/skills/inkforge-motif-tuning/SKILL.md)。

![模板快速调整](output/effect-motif-tuning.png)

## 回归测试题

| 测试题 | 文件 / 命令 | 硬门禁 |
|---|---|---|
| 救生艇（结构总图） | `examples/test-lifeboat.jsonl` | 960×640 PASS；480×320 WCAG 3.99 < 4.5（已知问题） |
| 救生艇（钢笔素描） | `examples/test-lifeboat-sketch.jsonl` | PASS |
| 救生艇（3D 放样） | `inkforge hull lifeboat_hull_loft` | 水密，STEP 回读 Pass |
| 毛驴（钢笔素描） | `examples/test-donkey-sketch.jsonl` | PASS |
| 阿里巴巴（简笔 / 素描 / 水墨 / 油画） | `examples/test-alibaba-{line,sketch,ink,oil}.jsonl` | PASS |
| 关系构图 | `examples/test-compose-scene.jsonl` | PASS，零绝对坐标 |
| 模板（总览 / 参数 / 矢量化 / 快速调整） | `examples/test-motif-{gallery,params,trace,tuning}.jsonl` | — |

```bash
cargo test --workspace --offline --features full   # 全量（本轮 294 通过）
cargo test --workspace                             # 不含 skia / resvg
cargo test -p render --features resvg              # resvg 黄金回归
cargo test -p render --features skia
cargo test -p inkforge --features full             # 含成品过期检测
```

改动渲染或模板时，用空用户库和空预置目录回放全部示例，对比产物是否逐字节一致：

```bash
for f in examples/test-*.jsonl; do
  INKFORGE_OUT=/tmp/now INKFORGE_MOTIF_DIR=/tmp/empty INKFORGE_PRESET_DIR=/tmp/empty INKFORGE_MOTIF_SAVE=0 \
    ./target/debug/inkforge serve < "$f" > /dev/null
done
```

## 代码结构

| crate | 职责 |
|---|---|
| `ink-core` | 笔迹真源、`Document`、图层角色、`Paint`、三次贝塞尔、JSON |
| `commands` | 原子命令批次、契约校验、版本锁；`compose` 关系构图、关系持久化与 `relayout` |
| `kernels` | 参数表达式、草图约束求解、特征树；`layout` 构图求解器 |
| `motifs` | 语义模板：JSON 资产、派生解析、姿态、口令参数、自检、规格卡、自动明暗、矢量化 |
| `exporters` | `DisplayOp` 指令流 → SVG / DXF；硬门禁、视觉评估、标注避让、工程四视图 |
| `render` | tiny-skia / resvg 后端与黄金回归 |
| `mesh3d` | 挤出、CSG、水密放样、STEP AP203 写出与回读、orbit 视图 |
| `providers` | 模型接入（omlx / Ollama / 离线）、版本化 Prompt、critic 循环 |
| `evidence` | 执行后回看：软件光栅化、量化 measure、diff 热力图 |
| `recognizers` / `geom-snap` / `grouping` | 文字 / 图形 / 工程识别路由、零模型几何规整、笔画分组 |
| `partcad` | 参数化打印零件：分层实体内核、形状识别、修改校验、六面照片合成 |
| `draft` | 草图底稿、候选关系、解释单编译、约束与偏离检查、本地解释 |
| `app` | CLI 与 MCP stdio 服务、模板库目录、`deliver` 与 `refine` 流程 |

其他目录：`motifs/` 工程预置模板与成品，`examples/` 回放用测试题，`tools/` 示例生成与 Prompt 对照实验脚本，`output/` 文档引用的效果图与标准产物。

## 文档

- [模型速览](LLM_Context.md)：给其他模型的项目总览
- [编码约定](AGENTS.md)
- [变更记录](CHANGELOG.md)
- [技术设计文档](docs/InkForge技术设计文档.md)：架构、各项设计与实验记录（只追加）
- [草图底稿驱动生成设计](docs/草图底稿驱动生成设计.md)
- [参数化零件工作台设计](docs/参数化零件工作台设计.md)
- [LLM 交互协议与离线 Prompt](docs/LLM交互协议与离线Prompt.md)
- [文档体系与维护规范](docs/文档体系与维护规范.md)
- [测试图质量收口报告](docs/测试图质量收口报告.md) · [渲染后端方案](docs/渲染后端方案.md) · [Canvas 能力与渲染后端定位](docs/Canvas能力与渲染后端定位.md)
- 项目技能：`.cursor/skills/inkforge-motif-tuning`、`.cursor/skills/inkforge-partcad`

## 许可

MIT OR Apache-2.0
