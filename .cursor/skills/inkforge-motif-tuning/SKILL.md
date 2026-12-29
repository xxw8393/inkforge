---
name: inkforge-motif-tuning
description: 快速调整 inkforge 语义模板（毛驴、人物、骆驼等）：用相对量口令旋转、缩放、胖瘦高矮、换色、镜像、转头/抬手、去掉帽子胡子，预览后存成可复用模板并烘焙成品。WHEN 用户说「模板转一下/放大缩小/换色/毛驴回头/低头/人物指路/马比驴大/人胖一点/孩子」、要新建派生模板、要预置一批模板、要按真实身高比例、或 notes 里出现「模板参数：」「模板自检」「规格卡」。
---

# inkforge 模板快速调整

模板坐标是 0..1 单位框（y 向下，y=1 为落地线），所有调整都是**相对量**，不重画几何。

## 1. 实例口令（写进 label，不改模板文件）

```
毛驴(facing=left, pose=walk+head_down, 颜色=棕, tail.rotate=15)
```

| 口令 | 含义 |
|---|---|
| `rotate=15` / `旋转=15` | 整体顺时针转 15°，转完自动重新落地 |
| `scale=0.8` / `缩放=0.8` | 以底边中点缩放（0.1~5） |
| `mirror` / `镜像=true` / `翻转` | 整体水平镜像（与 facing 叠加） |
| `facing=left` | 朝向 |
| `pose=a+b` | 叠加模板自带姿态 |
| `detail=0/1/2` | 剪影 / 加明暗 / 全细节 |
| `primary=#hex` / `颜色=棕` | 换色；角色 primary secondary accent skin hair metal dark line（中文：主色 辅色 点缀色 肤色 发色 金属色 深色 线色）；颜色名 红橙黄金绿青蓝紫粉棕褐黑白灰银 |
| `胖瘦=1.3` / `高矮=1.2`（`sx` / `sy`） | 只拉宽 / 只拉高，底边中点不动 |
| `身高=1.1` | 改标称身高（米），配合构图关系 `true_scale` |
| `hide=turban+beard` | 去掉槽位（连同挂件），如人物免冠无须 |
| `head.rotate=-25` | 槽位绕关节转；`.scale` `.sx` `.sy` `.dx` `.dy` `.mirror` 同理 |
| `neck+mane+head.rotate=40` | `+` 连成组一起动 |

自然语言对照：回头→`pose=look_back`；低头/吃草→`pose=head_down`；抬头→`pose=head_up`；
歪头→人物 `pose=tilt`；举手→`pose=raise`；持物→`pose=hold`；牵绳→`pose=lead`（这两种姿态按 `facing` 决定伸手方向，和别的对象相连时用 compose 的 `lead` / `hold` 关系）；戴笼头→`pose=bridle`；指路→`arm_r+hand_r.rotate=-70`；摇尾→`tail.rotate=20`；倾斜→`rotate`；
胖子→`胖瘦=1.3`；孩子→`身高=1.1, head.scale=1.2`；光头→`hide=turban`。

附属部件（`of`）随宿主动：转 `head` 时眼、耳、口鼻一起转。写错键/姿态/槽位时 notes 报
「模板参数：」并列出可用项。

## 2. 预览 → 调 → 存

```bash
# 看效果（一次最多 24 个，带自检 notes）
inkforge preview "毛驴(pose=look_back)" "骆驼(pose=head_down)" --name try
inkforge preview 毛驴 马 骆驼 阿里巴巴 孩子 --true-scale   # 按标称身高同比例，看相对大小
# MCP: inkforge_motif_preview {"labels":[...]}
inkforge motifs            # 列出模板及来源 builtin|preset|user|document
```

满意后存成模板（`define_motif`，成功即写入用户库）：

```json
{"op":"define_motif","motif":{"name":"回头马","match":["回头马"],"base":"马",
 "transform":{"head":{"mirror":true}}}}
```

- `transform`：`{"槽位|a+b|*":{"rotate":度,"scale":k,"stretch":[sx,sy],"move":[dx,dy],"mirror":true,"pivot":"关节名"|[x,y]}}`，在 replace/add/remove 之后应用。
- `height`：标称身高（米），派生继承 base。马 2.25 / 骆驼 2.3 / 毛驴 1.7 / 人 1.85 / 兔子 0.35 / 树 6。
- 体型差异用 `stretch`，不要只改 `height`：马 = 毛驴 + 腿以地面为支点拉长 + 其余上移 + 小耳：
  `{"leg_hind_far+leg_fore_far+leg_hind+leg_fore":{"stretch":[1,1.22],"pivot":[0.5,0.975]},"tail+body+neck+mane+head+saddle":{"move":[0,-0.087]},"ears":{"scale":0.72}}`
- 继承来的姿态（如毛驴的 walk 换腿）会自动套用派生层的 transform，`马(pose=walk)` 的腿同样拉长，不必为派生模板重写姿态；只有派生层自己在 `poses` 里写的姿态按派生坐标画、不再套用。
  （上移量 = 0.395 × (拉长倍数 − 1)，0.395 是毛驴腿长）。
- `poses`：`{"低头":{"transform":{"neck+mane+head":{"rotate":70,"pivot":"neck"}}}}`，可与 replace 混用。
- `joints`：`{"head":[x,y]}` 槽位转动支点；部件 `"of":"head"` 声明附属。
- 支点优先级：显式 pivot > 整个 key 同名关节 > 首个槽位关节 > 所选部件外接框中心。
- 自检会检查基础造型**和每个姿态**：部件断开、没落地都会报出。缩放头部这类改动容易在姿态里脱节，存前务必预览所有姿态。

## 3. 让本地模型可靠地画新模板

实测（Qwen3.8-27B，同一意图各 3 次）：决定成败的是**输出格式和结构信息**，不是模型能力。

| 给模型的 | 结果 |
|---|---|
| 只说「画双峰骆驼」 | 3/3 断开、不像 |
| base 毛驴 + 连接点，手写 `d` 控制点 | 结构对，但驼峰 0~1/3 |
| 同上，改用 `through` 关键点 | 3/3 清楚的双峰 |
| 关键点规格卡 + `through` | 3/3，最平滑一致 |

做法：
1. **四足兽 / 人物一律 `base` 派生**，只 replace 有区别的槽位（骆驼只换 body）。
2. **轮廓用 `through`**：按顺序列出带名字的关键点，引擎拟合平滑三次贝塞尔；`[x,y,"鞍凹",0]` 末尾 0 = 尖角。
3. 要精确或稳定一致时，在意图里给**关键点规格卡**：`臀 (0.18,0.47) → 峰1顶 (0.37,0.18) → …`，模型会逐点照抄。
4. 看 notes：自检会报部件断开、没落地、填充部件没面积、「从零画了 N 个与毛驴同名的槽位 → 改用 base 派生」。
5. **规格卡写成数据**：`"spec":{"tol":0.02,"points":{"body":[[0.37,0.18,"峰1顶"],…]}}`，notes「规格卡：」逐点报偏差，
   未命中的点进「模板自检」。核对的是本层 transform 之前的作画坐标，派生时整体挪动不算偏离。
   `deliver` 还会直接从意图文本里解析规格卡核对，不依赖模型是否照抄。
6. 模型只画实色剪影、一层明暗都没有时，`define_motif` 自动加 `"auto_shade":true`：补月牙暗部（贴右下轮廓）和高光，
   叠层 `of` 宿主、detail=1。自己画了 shade/light 叠层就不会自动补。

```json
{"op":"define_motif","motif":{"name":"骆驼","base":"毛驴","remove":["saddle","mane"],
 "palette":{"primary":"#c8a165"},
 "replace":{"body":[{"through":[[0.18,0.47,"臀"],[0.27,0.35,"后肩"],[0.37,0.18,"峰1顶"],
   [0.46,0.33,"鞍凹"],[0.56,0.20,"峰2顶"],[0.65,0.35,"前肩"],[0.76,0.42,"胸"],
   [0.70,0.66,"前腹"],[0.25,0.65,"后腹"]]}]}}}
```

## 4. 目录

| 目录 | 用途 |
|---|---|
| 仓库 `motifs/`（或 `INKFORGE_PRESET_DIR`） | 工程预置，随仓库提交，先加载 |
| `~/.inkforge/motifs/`（或 `INKFORGE_MOTIF_DIR`） | 用户库，`define_motif` 保存到这里，后加载可覆盖预置 |

| 仓库 `motifs/成品/` | 成品：每个预置展开成独立 JSON（不依赖 base）+ 缩略图，`总览.png`、`同比例.png` |

`INKFORGE_MOTIF_SAVE=0` 禁止保存。要把用户库里调好的模板变成工程预置，把 JSON 拷进 `motifs/`，然后：

```bash
inkforge bake                                   # 重新烘焙 motifs/成品/
cargo test -p inkforge --features full library  # 加载、自检、槽位校验、成品未过期且与原模板逐部件一致
```

派生 JSON 很短，是因为它只记录与 base 的差异；解析是确定性的，不会每次都调模型。成品是展开后的那份，给人看、拿到别处直接用。

可派生槽位：四足兽←毛驴（leg_hind_far leg_fore_far tail leg_hind leg_fore neck body mane head ears saddle，
关节 head ears neck tail leg_*；ears 挂在 head 上）；人物←阿里巴巴（robe sash arm_l arm_r hand_l hand_r head beard mustache turban foot_l foot_r，
关节 neck arm_l arm_r foot_r；鞋挂在 robe 上；姿态 walk / raise / tilt / hold / lead）。人物预置示例：胖商人（robe+sash stretch 1.4 + 手臂外移）、高个卫兵（身高 2.0 + 长矛；自带 walk：握矛的右手不摆）、孩子（身高 1.15 + 大头 + 短发）、女子（头巾 through + 去胡子）。

## 5. 人物骨架、外观与道具

人物（含 head、hand_l、hand_r 的正面角色，或写了 `"rig":"human"` 的模板）都能用：

- 动作 `pose=`：run sit kneel crouch bow lie fight carry shoulder ride lean reach point hug look_back look_back_lead；`pose=sit+hold` 可叠加。
- 视角 `view=front|three_quarter|side|back`，朝左再加 `facing=left`。
- 外观：`expr`（happy angry sad surprised scared sleep）`face` `hairstyle` `facial` `hat` `outfit` `build`（fat thin strong old child）`gesture`（fist open point）。取值不确定时故意写错一个，notes 会列全。
- 关节（度）：`waist hip neck arm_r elbow_r leg_r knee_r` 及左侧 `_l`；0 下垂，90 向前。
- 人群：`阿里巴巴(crowd=12, seed=3)`。
- 固化到模板：`"base":"阿里巴巴","figure":{"hat":"helmet","outfit":"armor"}`，参考 `motifs/骑士.json`。
- 和别的对象互动交给 compose：ride sit_on lean_on in face look_at point_at give hug chase confront lead hold。
- 新做手持道具：正面朝右画，写 `"faces":"right","height":米,"ports":{"grip":[x,y]}`；坐具写 `"seat"` 端口。
- 参考图矢量化人物：`inkforge vectorize 图.png 名字 --human`。
