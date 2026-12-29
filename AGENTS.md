# AGENTS.md — InkForge

本仓库是可控 AI 辅助绘图引擎。上级 `/Users/xuxingwang/AI/AGENTS.md` 管游戏引擎，不覆盖本项目。

## 开工

1. 先读 `LLM_Context.md`。
2. 任务涉及模板调参、派生、口令时，遵循 `.cursor/skills/inkforge-motif-tuning/SKILL.md`。
3. 任务涉及零件、六面照片、硬币参照、`/part`、`/views`、`part.json` 时，遵循 `.cursor/skills/inkforge-partcad/SKILL.md`。

## 铁律

- 模型产程序，内核做执行。规则进 Rust crate，网页只做渲染和输入。
- 核心 crate 零第三方依赖；JSON 用 `ink_core::json::J`。
- 先无画面测试，再做界面。每个修复配回归测试。
- 离线回放必须逐字节可复现。
- 不把 omlx / 模型 API key 写入仓库、日志或文档。
- 专题设计文档冻结稿只追加，结论写文末，并带日期、分支、commit、路径。
- 用户没明确要求就不要提交。

## 落点

| 改什么 | 落在哪 |
|---|---|
| 草图识别、分组、规整 | `geom-snap` / `grouping` / `recognizers` / `draft` |
| 模板与口令 | `motifs`，预置在 `motifs/` |
| 零件几何、识别、六面合一 | `partcad` |
| 画布、零件页、HTTP | `crates/app/src/studio*`、`part*` |
| Prompt | `providers/src/prompts.rs`；零件补全提示词在 `app/src/part.rs` |

## 验收

```bash
cargo test --workspace --offline --features full
```

改渲染或模板时，再用空用户库回放 `examples/test-*.jsonl`，对比产物。宣称完成前必须有本轮测试输出。
