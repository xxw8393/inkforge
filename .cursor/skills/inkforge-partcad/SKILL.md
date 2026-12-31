---
name: inkforge-partcad
description: 维护 inkforge 零件工作台与六面照片建模：单张照片或草图出参数化零件，按角度上传带硬币的六面照并合成，校验 cross 横孔与 part.json。WHEN 用户说「做零件/六面建模/六张照片/一元硬币/前后左右上下/横孔/STL」、要改 /part 或 /views、要改 partcad 识别或 fuse、或 notes 里出现尺寸对不上、盲孔、凸台。
---

# inkforge 零件与六面建模

铁律：照片和草图只提供测量；几何由 `partcad` 从 `part.json` 算出。模型只写 `set` / `add` / `del`，不写网格。

## 1. 先判断任务

| 输入 | 走哪条 | 真源 |
|---|---|---|
| 一张照片或一份草图 | `/part`、`inkforge part` | `recognize.rs`、`part.js` |
| 多面正对照片 | `/views` 独立页 | `views.rs`、`part-views.js` |
| 已有零件，一句话改参数 | `assist` + `ops` | `part.rs` 的 `SYS`、`ops.rs` |

`/views` 打开就是上传页；`/part` 会恢复上次零件。合成后的零件仍由 `/part` 打开。

## 2. 六面拍摄与坐标

格子顺序：前、后、左、右、上、底，对应 `front back left right top bottom`。每格一张，正对，旁边放同一枚圆参照物（默认 25 mm）。建议六张，最少两个不同方向。

物体坐标 X 右、Y 后、Z 上。图像右方/上方：

- `top` (+X,+Y) · `bottom` (-X,+Y) · `front` (+X,+Z)
- `back` (-X,+Z) · `left` (-Y,+Z) · `right` (+Y,+Z)

接口：`cut` 带 `views:true`；`look` 返回硬币和痕迹；`fuse` 收 `{name,shapes,marks,k?,q?,flip?}`。最少两向，单面 `fuse` 应失败。同一方向尺寸差超过 6% 要提示，不要静默平均掉。

## 3. 改代码时

1. 先补 `crates/partcad/tests/views.rs` 或 `crates/app/tests/part.rs` 的失败用例，再改 `views.rs` / 页面。
2. 六角剪影不要当方板去斜。圆参照物的圆度门槛按栅格误差放宽，不要按理想圆卡死。
3. 未标定的侧视图若又高又窄，旋转搜索会误选；侧视应压低这种姿态。
4. 板件侧面台阶：底层之上是凸台，截面取两侧区间与俯视的交集。横孔只加在板件，盲横孔从该侧面起算。
5. 页面：`part.html` + `part.js` + `part-views.js`；`/part` 与 `/views` 共用这一页。改 HTML 后重新编译，旧二进制没有 `/views`。

## 4. 模型与人

- 智能补全：有多面照片时 `assist` 带 `multi:true`，附图是拼图。提示词增加 `cross`，不改 `inkforge-ir-v2`。
- 无模型时补全走规则；带 `ask` 的修改在无模型时返回 503。
- 人可以换面、旋转、镜像、重选硬币和零件、去掉误认的孔。刷新后已上传照片从 `<输出目录>/session/` 恢复；点“清空重来”才会丢掉。

## 5. 禁令

| 不要 | 要 |
|---|---|
| 让模型直接输出 STL / 顶点 | 输出 `part.json` 或 ops，内核生成网格 |
| 六面照片丢进单张 `/part` 识别当完成 | 走 `/views` → `look` → `fuse` |
| 各面用不同参照物还当已标定 | 同一枚硬币；缺的面用共用边推算并提示 |
| 把透视、反光当已解决问题 | 写入限制；真实六面照片尚未验收 |
| 把 API key 写进文档或测试 | 运行时读本机配置 |

## 6. 自检

```bash
cargo test -p partcad --offline --test views
cargo test -p inkforge --offline --features full --test part
cargo test --workspace --offline --features full
```

浏览器：`inkforge studio --no-open`，打开 `/views`，确认六格引导、上传、合成后能改参数并导出 STL。合成图尺寸误差应在约 1 mm 内；真实照片结论未落地前不要写成已验证。
