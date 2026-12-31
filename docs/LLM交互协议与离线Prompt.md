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

## 5. 追加：协议升级 `inkforge-ir-v2`（关系构图）

> **日期**：2026-12-28 · **锚定**：`main` / 基线 `dec95b1`（dirty） · **真源**：`crates/providers/src/prompts.rs`

- `PROMPT_VERSION = "inkforge-ir-v2"`；`PLAN_SYSTEM_PROMPT` 新增 op 8 `compose`，构图首选关系表达，接地/同尺度/相对大小不再手算坐标。
- `compose` 输入：`parts`（`name` 唯一；`shape` = rect / ellipse / motif / text / path / poly / line；可选 `w` / `h` / `aspect` / `hint` / `layer` / `paint` / `z_order` / `locked`）+ `relations`（on / left_of / right_of / above / below / align / same / ratio / set / range / attach / inside / center_in / aspect / distribute / front）。
- 关系作用于实际画出的范围；等比语义模板（人物/动物/树）宽高比固定，勿指定 `aspect`。
- 反馈通道：冲突 → `inkforge_apply` 返回 `{"ok":false,"rejected":"Unsatisfiable(…冲突关系…)"}`；成功 → `notes` 列出未完全约束的分量，模型据此补关系。
- critic 循环执行模型原程序；被拒原因记入 `LoopReport::rejections` 并作为下一轮意图的一部分回灌。
- 更正：§1 表中“默认 `INKFORGE_ENDPOINT=http://127.0.0.1:11434/…`”与代码不符，`CurlProvider::default()` 实际默认 OpenAI 端点，本地 Ollama 需显式设置环境变量（见技术设计文档 §14.2）。

## 6. 追加：持久关系与参数化改图（仍属 `inkforge-ir-v2`，未发布前扩充）

> **日期**：2026-12-28 · **锚定**：`main` / 基线 `dec95b1`（dirty） · **真源**：`crates/providers/src/prompts.rs`、`crates/commands/src/compose.rs`

- `compose` 落地的关系会持久保存；之后任何批次破坏它，`inkforge_apply` 都返回 `{"ok":false,"rejected":"RelationBroken(…tag…)"}`。tag 可在 `inkforge_inspect.relations` 中查到。
- op 9 `relation`：`{"op":"relation","action":"delete","part":"部件名"}`（解除涉及该部件的全部关系）或按 `"tag"` 精确解除。
- op 10 `relayout`：`{"op":"relayout","parts":[可动部件...],"relations":[新关系...]}`。按全部持久关系 + 新关系重新求解；依赖被改部件的部件必须一并列出，否则视为只读，并因冲突被拒绝。
- 修改旧关系的固定写法：同一批次内先 `relation delete` 旧 tag，再 `relayout` 写入新关系。不要用 `transform` 逐个挪动，门禁会拒绝。

## 7. 追加：模板 v2 与视觉评估（仍属 `inkforge-ir-v2`）

> **日期**：2026-12-28 · **锚定**：`main` / 基线 `dec95b1`（dirty） · **真源**：`crates/providers/src/prompts.rs`、`crates/exporters/src/aesthetics.rs`

- 规划 Prompt 列出了常用 motif label（阿里巴巴、大盗、毛驴、山洞、宝箱、油罐、树林、棕榈、岩石、灌木、太阳、云等），并说明两点：
  - 模板自带配色、明暗与接触阴影，不要再叠阴影或描边。
  - `paint` 只覆盖主色、线色和线宽，适合做远景减饱和这类整体调色。
- `inkforge_effect` / `inkforge_verify` 新增 `aesthetics`：`{"total":0..1,"raster":bool,"criteria":[{key,score,weight,detail}],"advice":[…]}`。advice 点名部件，并给出建议用的关系（如 `on`、`ratio h`）。
- 审阅 Prompt 把 AestheticReport 排在 Hard Gates 与比例 / 接地问题之后，要求优先采纳 advice 中最靠前的 1~2 条。离线 `LocalCritic` 行为相同。

## 8. 追加：本地模型默认配置（取代 §1 表中的端点说明与 §5 的更正）

> **日期**：2026-12-28 · **锚定**：`main` / 基线 `dec95b1`（dirty） · **真源**：`crates/providers/src/http.rs`

- macOS 默认连 **omlx**：端口和 API key 运行时从 `~/.omlx/settings.json` 读取（`server.port` / `auth.api_key`），key 不写入仓库或日志。
- Windows / Linux 默认连 **Ollama**：`http://127.0.0.1:11434/v1/chat/completions`，不需要鉴权。
- 模型名不写死：向 `/v1/models` 自动发现第一个对话模型。服务不可用时，`deliver` 等流程降级到 `LocalProvider`，核心绘制不中断。
- 覆盖方式：`INKFORGE_ENDPOINT` / `INKFORGE_MODEL` / `INKFORGE_API_KEY`（或 `INKFORGE_KEY_ENV`）/ `INKFORGE_TIMEOUT`。例如改连 OpenAI：设置 `INKFORGE_ENDPOINT=https://api.openai.com/v1/chat/completions`、`INKFORGE_MODEL=…`、`INKFORGE_KEY_ENV=OPENAI_API_KEY`。
- 状态摘要新增 `parts=[已有部件名]`，关系只能引用部件名、区域名或 canvas。“未知部件”拒绝信息会列出可引用的名字，供模型下一轮自行纠正。

## 9. 追加：模板参数与 `define_motif`（仍属 `inkforge-ir-v2`）

> **日期**：2026-12-28 · **锚定**：`main` / 基线 `dec95b1`（dirty） · **真源**：`crates/providers/src/prompts.rs`、`crates/motifs/src/def.rs`

- **模板参数**：部件写 `"params":{"facing":"left","pose":"walk","detail":1}`，或直接写在 label 里：`毛驴(facing=left, pose=walk)`。
  - `facing`：水平镜像。
  - `pose`：模板自带的姿态，目前有人物 `raise`、毛驴 `walk`。
  - `detail`：0 剪影，1 加明暗，2 全细节。
- **op 11 `define_motif`**：`{"op":"define_motif","motif":{name, match, class, faces, fit, palette, parts, poses}}`。
  - 坐标是 0..1 的单位方框，y 向下，底边 y=1 是落地线。
  - 部件几何：`d`（只用绝对 M/L/C/Z）、`ellipse`、`line`、`poly` 或 `polygon`。
  - `style`：fill、stroke、outline、dashed、softfill。
  - `ink`：实色角色 primary、secondary、skin、hair、accent、metal、dark、line；半透明明暗 shade、light、spec、glow；接触阴影 shadow。
  - 派生：`"base":"毛驴","replace":{"槽位":[…]},"add":[…],"remove":[…]`。
  - 内置模板名需要显式 `"override":true` 才能覆盖。
- **同批可用**：同一批次内先 `define_motif` 再 compose 即可。批次失败时模板一并回滚；成功后存进用户模板库。
- **回灌**：
  - 找不到模板时，notes 报“无模板（画成虚线占位）”，视觉评估的“模板覆盖”项扣分。
  - 模板有结构问题时，notes 报“模板自检”（部件断开、没落地）。
  - 两者都排在 critic 反馈的最前面。
- **状态摘要**：新增 `motifs=[用户模板名]`。
- **工具**：`inkforge_motifs` 查询模板库（槽位、姿态、单个模板 JSON）；`inkforge_vectorize` 把参考图 PNG 矢量化为模板，返回可直接使用的 `define_motif` JSON。

## 10. 追加：模板快速调整口令（仍属 `inkforge-ir-v2`，向后兼容）

> **日期**：2026-12-28 · **锚定**：`main` / 基线 `dec95b1`（dirty） · **真源**：`crates/providers/src/prompts.rs`（“快速调整口令”段）、`crates/motifs/src/def.rs`

- **实例口令**（写在 label 里，相对量，不改模板文件）：
  - 整体：`rotate=度`（顺时针为正，转完自动重新落地）、`scale=倍数`（0.1~5，以底边中点为支点）、`mirror` / `镜像=true`（与 facing 叠加）。
  - 换色：`primary|secondary|accent|skin|hair|metal|dark|line=#hex`，或用中文角色加颜色名，如 `颜色=棕`（颜色即主色）。
  - 局部：`槽位.rotate|scale|dx|dy|mirror`，多个槽位用 `+` 连成组一起动，如 `neck+mane+head.rotate=40`。支点自动取模板关节，附属部件（眼、耳等）跟着宿主一起动。
  - 姿态：`pose=a+b` 叠加。毛驴有 `walk`、`look_back`、`head_down`、`head_up`；人物有 `raise`、`tilt`。
  - 例：`毛驴(facing=left, pose=walk+head_down, 颜色=棕, tail.rotate=15)`。
- **自然语言对照**（Prompt 内置）：回头 → `pose=look_back`；低头/吃草 → `head_down`；抬头 → `head_up` 或 `head.rotate=-20`；倾斜 → `rotate`；放大缩小 → `scale`；换色 → `颜色=`；指路 → `arm_r+hand_r.rotate=-70`；摇尾 → `tail.rotate`。
- **`define_motif` 新增字段**：
  - `"transform":{"槽位|a+b|*":{"rotate","scale","move":[dx,dy],"mirror","pivot":"关节名"|[x,y]}}`：派生和姿态都可以使用。
  - `"joints":{"名":[x,y]}`：声明关节。
  - 部件 `"of":"宿主槽位"`：声明附属部件。
  - transform 引用了不存在的槽位时，整批拒绝（Parse 错误），模板注册回滚。
- **回灌**：参数名、姿态、槽位写错时，notes 报“模板参数：…（可用：…）”。“模板自检”现在也检查每个姿态。
- **工具**：`inkforge_motif_preview {labels:[…], name?}` 返回 `{ok, file, notes}`，用来在提交前看调整效果。`inkforge_motifs` 的列表新增 `source` 字段（builtin / preset / user / document）。
- **模板目录**：仓库 `motifs/` 是工程预置（先加载）；`~/.inkforge/motifs/` 是用户库（后加载，`define_motif` 保存到这里）。

## 11. 追加：`through` 关键点几何与派生强制（仍属 `inkforge-ir-v2`，向后兼容）

> **日期**：2026-12-28 · **锚定**：`main` / 基线 `dec95b1`（dirty） · **真源**：`crates/providers/src/prompts.rs`、`crates/motifs/src/def.rs` · 实验依据见设计文档 §16.12

- **部件几何新增 `through`**：`{"through":[[x,y],[x,y,"名字"],[x,y,"名字",0],...],"closed":true}`。
  - 按轮廓顺序列出关键点，引擎用 Catmull-Rom 算法拟合成平滑三次贝塞尔；末尾写 0 表示尖角。
  - 默认闭合；`"closed":false` 为开放线，此时默认描线。
  - 坐标范围和 `d` 一样是 [-0.5, 1.5]；闭合至少 3 个点，开放至少 2 个。
- **Prompt 规则**：
  - 轮廓首选 `through`。
  - 意图里给了“名字 (x,y) → …”形式的规格卡时，逐点照抄。
  - 四足动物和人物必须 `base` 派生（毛驴 / 阿里巴巴），Prompt 内附连接点坐标，新 body 须盖住这些点。
- **新增回灌**：
  - “填充部件没有面积”：零宽闭合线。
  - “从零画了 N 个与「毛驴」同名的槽位：改用 base 派生”。
- **降级**：`LocalProvider` 改为在模板库（内置、预置、用户）里按名字或关键词匹配意图，不再使用写死的 6 个关键词。
- **复现实验**：`python3 tools/motif_prompt_exp/run.py A_vague,B_struct,C_spec,D_through,E_spec_through 3`。

## 12. 追加：真实比例、体型口令、规格卡数据、自动明暗、相对 override（仍属 `inkforge-ir-v2`，向后兼容）

> **日期**：2026-12-28 · **锚定**：`main` / 基线 `dec95b1`（dirty） · **真源**：`crates/providers/src/prompts.rs`、`crates/motifs/src/def.rs`、`crates/commands/src/{lib,compose}.rs` · 设计与实验见设计文档 §16.13

- **模板字段**：
  - `"height":米`：标称身高，沿 base 继承。
  - `"spec":{"槽位":[[x,y,"名"],...],"tol":0.02}`：规格卡关键点，引擎逐点核对。
  - `"auto_shade":true`：自动补暗部和高光。define_motif 新增填充部件却没有明暗叠层时，引擎会自动开启并在 notes 中说明。
  - transform 新增 `"stretch":[sx,sy]`：非等比拉伸，在 scale 之前执行。
- **compose 关系**：`{"rel":"true_scale","items":["名","名",...]}`：按标称身高确定高度比例；组里只需给一个对象写 h。若有对象没有身高，整批拒绝。
- **实例口令**：`胖瘦=`/`sx=`、`高矮=`/`sy=`、`身高=`/`height=`、`隐藏=槽位`（`去掉`/`hide`）；槽位级 `槽位.sx=` / `槽位.sy=`。新槽位：毛驴 `ears`，人物 `mustache`。
- **override_slot 相对量**：对模板实例，`{"op":"override_slot","slot":"head","patch":{"rotate":-20}}`（无 shape，只有 rotate/scale/move/sx/sy 等相对键）等价于写入实例口令 `head.rotate=-20`，并按模板参数校验。
- **回灌**：
  - define_motif notes 附 “规格卡：「X」规格卡 a/b 点命中（容差…，最大偏差…）：槽位.名 (x,y) 偏 d”。
  - 未命中的点进入模板自检：“规格卡未命中 n/m…应过 (x,y) 实偏 d”。
  - 意图里写了“名 (x,y) → …”形式的规格卡，而模型的模板没有自带 `"spec"` 时，流水线用意图卡核对，并把偏差回灌到下一轮。
  - 锁定对象错误附说明：只改本次新建的对象，原有对象可以作为 `on` 的承托面。
- **critic 证据**：主体、接地、取景、相切只看本次意图新建的对象；区域底边算地面。
- **工具**：`inkforge_motif_preview` 新增 `true_scale` 参数；CLI 新增 `inkforge bake [--out DIR]` 与 `preview --true-scale`。

## 13. 追加：默认尺寸、关系取代、评审扣分口径（仍属 `inkforge-ir-v2`，向后兼容）

> **日期**：2026-12-28 · **锚定**：`main` / 基线 `dec95b1`（dirty） · **真源**：`crates/providers/src/prompts.rs`、`crates/commands/src/compose.rs`、`crates/app/src/flow.rs` · 设计与实验见设计文档 §16.14

- **true_scale 不写 h**：引擎给组里最高者取所在区域内仍能满足全部关系的最大高度（不超过区域高的 75%），notes 写明取值；想要别的大小，给组里任一部件写 h。
- **关系取代**：compose / relayout 新写的关系，与旧关系同族（left_of/right_of、above/below、同名关系）、同属性且涉及同一组对象时，自动取代旧关系，notes 附 “新关系取代同类旧关系 tag”。其他旧关系仍需 `relation delete`。
- **评审证据**：`gate_score=` 改为 `gates=全部通过(扣分0)` / `gates=扣分x:失败项`；评审 Prompt 明确 HardGates score、gates、error、网格误差都是越小越好。
- **姿态**：派生模板继承的姿态自动跟随派生层的 transform（如 `马(pose=walk)` 的腿同样拉长），模型无需为派生模板重写姿态。

## 14. 追加：召回摘要、几何装配关系、结构化构图字段（仍属 `inkforge-ir-v2`，向后兼容）

> **日期**：2026-12-29 · **锚定**：`main` / `c276d5d`（dirty） · **真源**：`crates/providers/src/{prompts.rs,schema.rs,lib.rs}`、`crates/commands/src/compose.rs`、`crates/app/src/flow.rs` · 设计见设计文档 §16.15

- **场景摘要**：规划状态在原有 `parts=` / `motifs=` 之外，按意图附加 `recalled_motifs=[名(h=米,poses=…,slots=…)]`。构图时优先使用召回名和槽位。
- **新关系**：`concentric{a,b}`、`center_distance{a,b,dist}`、`equal_radius{a,b}`、`tangent{a,b}`、`center_h{a,b}`、`center_v{a,b}`、`symmetric{a,b,axis}`、`snap{a,a_port,b,b_port}`。`snap` 只作用于带 `ports` 的语义模板；法兰盘端口 `center`/`bolt_0..bolt_7`，六角螺栓 `shank`/`head`。
- **Batch Schema**（`INKFORGE_SCHEMA_MODE=json_schema`）：约束 `compose.parts`（name/shape/label/hint/w/h）、`relations[].rel` 枚举，以及 `define_motif.motif` 的 name/parts/ports。
- **画风**：`INKFORGE_STYLE` 只影响 SVG / 效果图 / skia 渲染，不进 DXF，也不改变未设置时的默认画面。

## 15. 追加：可行动评审信号、规格卡路径、工程零件参数（仍属 `inkforge-ir-v2`，向后兼容）

> **日期**：2026-12-29 · **锚定**：`main` / `c276d5d`（dirty） · **真源**：`crates/providers/src/{prompts.rs,critic.rs}`、`crates/app/src/flow.rs`、`crates/motifs/src/def.rs` · 设计见设计文档 §16.16

- **评审证据**：在 `worst` / `error` / `gates` / `aesthetic` / `advice` 之外增加 `intent`、`scale`、`contact`、`spec`、`grid`。前四项是主修复信号，0 表示该项成立；`grid` 与 `error` 只是相对参考图的亮度差辅证。
- **评审 Prompt**：HardGates 仍是扣分，0 / “全部通过” 表示没有阻断问题。优先修意图主体、真实比例、接地遮挡、模板自检和规格卡（含顺序与点间鼓包）。主项成立时不要为了压低最差网格去改已经站住的画面。
- **规格卡**：关键点命中后还核顺序和相邻点之间的鼓包；未命中写入模板自检并回灌下一轮。
- **工程零件参数**：`齿轮(齿数=16,孔径=0.2)`、`法兰盘(孔数=6,孔径=0.36)`、`六角螺栓(规格=M12)`。法兰写了 `孔数=` 后，`snap` 端口变成 `bolt_0..bolt_{n-1}`。不写参数时保持默认图标与原来的 `bolt_0..bolt_7`。

## 16. 追加：持物与牵绳（仍属 `inkforge-ir-v2`，向后兼容）

> **日期**：2026-12-29 · **锚定**：`main` / `c276d5d`（dirty） · **真源**：`crates/commands/src/compose.rs`、`crates/providers/src/{prompts.rs,schema.rs}`、`crates/app/src/flow.rs` · 设计见设计文档 §16.17

- **姿态**：人物 `pose=hold`（持物）、`pose=lead`（牵绳），可用中文别名；这两种姿态下 `facing` 决定手伸向哪边。毛驴系 `pose=bridle`（笼头）。
- **lead**：`{"rel":"lead","a":"人","b":"马","side"?:"left|right","gap"?:像素,"hand"?:"hand_l|hand_r","at"?:[u,v],"occlusion"?:"behind|grip|front"}`。a 须有 `hand*` 槽位。引擎补姿态、朝向、笼头、间距、落地和缰绳，`side` 指 b 在 a 的哪一侧。两者之间的横向次序关系只取方向。
- **hold**：`{"rel":"hold","a":"人","b":"物","at"?:[u,v],"hand"?:…,"side"?:…,"occlusion"?:…}`。`at` 是 b 可视盒上的归一化握点。
- **occlusion**：`behind` b 在身后；`grip` b 在身体前、拳下；`front` b 在最前。lead 默认 `behind`，hold 默认 `grip`。
- 两种关系 compose 和 relayout 都能用；relayout 里双方都应列入 `parts` 才能改姿态和朝向。用 `relation delete` 解除后缰绳随之消失。
- **评审**：意图要求“牵着”而未落实 lead 时，intent 增加 0.5，advice 首条给出 relayout + lead 的写法。

## 17. 追加：人物骨架与互动关系（仍属 `inkforge-ir-v2`，向后兼容）

> **日期**：2026-12-29 · **锚定**：`main` / `c276d5d`（dirty） · **真源**：`crates/motifs/src/rig.rs`、`crates/commands/src/act.rs`、`crates/providers/src/{prompts.rs,schema.rs}` · 设计见设计文档 §16.18

- **动作** `pose=`：stand walk run sit kneel crouch bow lie fight carry shoulder ride lean reach point hug look_back look_back_lead，可叠 `+hold` / `+lead` / `+hold_l` / `+lead_l`。
- **外观**：`view`、`expr`、`face`、`hairstyle`、`facial`、`hat`、`outfit`、`build`、`gesture`、`crowd`、`seed`；写错时 notes 列出全部取值。键和值都认常用中文。
- **关节**（度）：`waist hip neck arm_l|r elbow_l|r leg_l|r knee_l|r`。肢体 0 下垂、90 向前。
- **模板**：`"figure":{…}` 固定上述参数；自画正面人物写 `"rig":"human"` 启用骨架，`"rig":"none"` 关闭。道具加 `"ports":{"grip":[x,y]}`、`"faces":"right"` 和 `"height"`，坐具加 `"seat"` 端口。
- **互动关系**：公共字段 `{rel,a,b,side?,gap?,at?}`，a 是人物，`side` 是 b 在 a 的哪边。
  - `ride` / `sit_on` / `in`：a 由 b 承托，`at` 可指定落点；给 b 写 on。
  - `lean_on`：a 背靠 b。
  - `face` / `look_at` / `point_at` / `chase` / `confront`：`gap` 为像素间距。
  - `hug`、`give{a,b,item?}`：贴身关系。
- **hold / lead**：`hand` 取 left / right / hand_l / hand_r；省略时第二条自动用另一只手。两个人之间的 lead 是牵手。
- **召回**：`recalled_motifs` 里 `rig=human` 为可摆动作的人物，`grip=hand` 为可直接持握的道具。
- **评审**：意图里的拿、骑、坐、靠、递、抱、追、对峙、指向没有对应关系时计入 intent，并给出 relayout 写法。

## 18. 追加：草图解释单（仍属 `inkforge-ir-v2`，向后兼容）

> **日期**：2026-12-29 · **锚定**：`main` / `505e0b205f6e`（dirty） · **真源**：`crates/providers/src/refine_prompt.rs`、`crates/draft/src/compile.rs`、`crates/commands/src/{compose,act}.rs`、`crates/app/src/{refine,serve}.rs` · 设计见设计文档 §16.19

- **Prompt**：`inkforge prompt refine` 导出 `REFINE_SYSTEM_PROMPT`。`CurlProvider::refine` 只要求 JSON 对象。其余提示词不变。
- **解释单**：`{items, accept?, relations?, scale?, dims?, extra?, motifs?}`，字段以提示词和 `examples/draft/*.plan.json` 为准。条目用 `use` 引用 `gN`/`pN`，`as` 取 keep/place/trace/guide/ignore。
- **解释单专有关系**：`horizontal` `vertical` `parallel` `perpendicular` `equal_length` `coincident` `length` `touch`；`symmetric` 可写 `about`。
- **compose 部件可选字段**：`shape:"geometry"` + `geometry`（同 `add_object` 的几何写法）、`source_strokes`、`supersedes`、`origin`、`confidence`、`fixed`。
- **互动关系可选字段**：`keep_gap:true` 让有间距的互动保持原站位。
- **MCP**：`inkforge_draft{ink|path, intent?, full?}` 返回摘要 `state` 与规则 `rules`；`inkforge_refine{plan?, intent?, labels?, ink|path?, replace?}` 成功后替换当前场景（可撤销），失败返回 `rejected` 或 `check.failures`。

### 18.1 追加：地形描形与尺寸数值

> **日期**：2026-12-29 · **锚定**：`inkforge` `main` / `505e0b205f6e`（dirty） · **真源**：`crates/providers/src/refine_prompt.rs`、`crates/draft/src/{numbers,terrain}.rs`、`crates/app/src/refine.rs`

- CLI `refine` 调用模型时，若模型把地形模板 `place` 到已画出的轮廓上，引擎可把该条目改写成 `trace`，写入 `plan.json`，并用可选字段 `instead_of` 记下被替代的模板名，供意图核对。直接提交的解释单不改写。
- 尺寸免查也认意图里的汉字数字和全角数字；解释单里仍写数值。

### 18.2 追加：本地画布接口

> **日期**：2026-12-29 · **锚定**：`inkforge` `main` / `505e0b205f6e`（dirty） · **真源**：`crates/app/src/{studio.rs,studio.html}`

`GET /api/info`；`POST /api/draft{ink}`；`POST /api/refine{ink, intent?, labels?:[{strokes, value}], offline?}`，`value` 写法同 `--label`。接口只服务于自带页面，提示词不变。

### 18.3 追加：照片素材接口

> **日期**：2026-12-29 · **锚定**：`inkforge` `main` / `505e0b205f6e`（dirty） · **真源**：`crates/motifs/src/photo.rs`、`crates/app/src/{photo.rs,cutout.swift,studio_photo.js}`

`/api/info` 的模板项增加 `mine`。新增 `POST /api/photo/cut{w,h,rgba,mode?}`、`/api/photo/build{id,mask?,colors?,simplify?,outline?,shadow?,class?}`、`/api/photo/save{draft,name,aliases?,class?,faces?,height?,palette?}`、`/api/motif{label}`。像素和蒙版用 base64；名称冲突返回 409，会话过期返回 410。实例微调用既有的 `名字(mirror=1, rotate=15)` 写法，提示词不变。

## 19. 追加：零件工作台接口

> **日期**：2026-12-29 · **锚定**：`inkforge` `main` / `505e0b205f6e`（dirty） · **真源**：`crates/partcad/`、`crates/app/src/{part.rs,part.html,part.js}`

`GET /part`、`GET /api/part/info`；`POST /api/part/{cut,trace,recognize,build,apply,scale,confirm,assist,export,save}`，除输入类外都带 `part`。`assist` 无模型时补全退回规则，带 `ask` 的修改返回 503。模型输出 `{name?,summary,kind?,ops:[{op:"set"|"add"|"del",…}]}`，由 `partcad::ops` 逐条校验；提示词在 `crates/app/src/part.rs`，`CurlProvider::ask_json` 可附带一张图。与 `inkforge-ir-v2` 无关。

### 19.1 追加：六面照片接口

> **日期**：2026-12-29 · **锚定**：`inkforge` `main` / `505e0b205f6e`（dirty） · **真源**：`crates/partcad/src/views.rs`、`crates/app/src/{part.rs,part-views.js}`

`GET /views`。`POST /api/part/cut` 带 `views:true`；`POST /api/part/look{id,at?,coin?,pick?,sens?}` 返回 `coin`、`coins`、`shapes`、`marks`；`POST /api/part/fuse{views:[{name,shapes,marks,k?,q?,flip?}],kind?}` 返回 `part`、`notes`、`turns`。`build` 的面增加 `lateral`。`assist` 带 `multi:true` 时附图按多面拼图理解，提示词增加 `cross` 特征。

### 19.2 追加：模型阅读入口

> **日期**：2026-12-29 · **锚定**：`inkforge` `main` / `505e0b205f6e`（dirty） · **真源**：`LLM_Context.md`、`crates/app/src/part.rs`

二维绘制协议仍以 `inkforge-ir-v2` 为准。零件补全提示词不在本协议里，真源是 `part.rs`。其他模型建立项目上下文时先读仓库根目录 `LLM_Context.md`，接口细节仍以本文 §18–§19 和代码为准。

### 19.3 追加：网页补齐接口

> **日期**：2026-12-31 · **锚定**：`inkforge` `main` / `0de8ecf`（dirty） · **真源**：`crates/app/src/{studio.rs,part.rs,photo.rs}`

画布：`POST /api/refine/cancel`；`GET /api/refine.png?dir=` 返回该次生成的 `refined.png`。素材：`POST /api/photo/rename{name,to}`、`POST /api/photo/drop{name}`，内置模板返回 403。零件：`POST /api/part/views{op:save|load|clear,state?}`、`POST /api/part/src{id}|{w,h,rgb}`、`GET /api/part/shot.png?id=`、`GET /api/part/src.png`、`POST /api/part/rename{name,to}`、`POST /api/part/drop{name}`。提示词不变。
