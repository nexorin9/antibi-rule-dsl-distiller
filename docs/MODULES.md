# 模块与 task.json id 映射

> 本文维护 M-1..M-6 模块到 `task.json` 中具体任务 id 的对应表；
> **手动校对**而非自动生成，避免 task 漂移与模块归属错位。
> 任务增删时同步更新本文；CI 不强校验但 `tests/docs_check.rs` 校验每篇 docs 首行 H1 与中文标题。

## 模块总览

| 模块 | 主题 | 主线 task 范围 |
|------|------|----------------|
| M-1 | 反迁移核 | T02–T13（12 条） |
| M-2 | DSL 编译校验核 | T14–T16（3 条） |
| M-3 | 回放与 benchmark | T17–T21（5 条） |
| M-4 | 审计与人工闭环 | T22–T25（4 条） |
| M-5 | 输出与 CLI | T26–T28（3 条） |
| M-6 | 产品化收口 | T29–T40（12 条，含清理） |

合计 40 条（task id 1 为脚手架 / 不归入上述 6 模块；task id 40 为发布前清理）。

## M-1 · 反迁移核（T02–T13）

| task id | 标题 | 主要源文件 | 主要测试 |
|---------|------|------------|----------|
| T02 | SQL loader（tree-sitter-sql + 来源坐标） | `src/ingest/sql_loader.rs` | `tests/sql_loader.rs` |
| T03 | Config loader（Python / JavaScript if-else tokenizer） | `src/ingest/config_loader.rs` | `tests/config_loader.rs` |
| T04 | Excel loader（calamine + 三元组坐标） | `src/ingest/excel_loader.rs` | `tests/excel_loader.rs` |
| T05 | Unified IR 与 SourceAnchor | `src/ingest/mod.rs` | `tests/unified_ir.rs` |
| T06 | Domain dictionary（药物分类 / 医师职级 / 前置条件枚举） | `src/domain/{drug_class,doctor_level,precondition,time_window,evidence}.rs` | `tests/domain_dict.rs` |
| T07 | 谓词识别（drug_class / drug / dose / 给药路径） | `src/domain/predicate.rs` + `src/ingest/predicate_id.rs` | `tests/predicate_id_drug.rs` |
| T08 | 谓词识别（doctor_level / microbiology / time_window） | `src/ingest/predicate_id.rs` | `tests/predicate_id_clinical.rs` |
| T09 | Rule skeleton 聚合启发式 | `src/domain/rule_skeleton.rs` + `src/ingest/skeleton_group.rs` | `tests/skeleton_group.rs` |
| T10 | Unmapped 节点显式化 + reason_enum 体系 | `src/domain/unmapped.rs` | `tests/unmapped.rs` |
| T11 | emit_skeletons CLI + 边界 fixture + 性质测试 | `src/cli/emit_skeletons.rs` | `tests/edge_fixtures.rs` + `tests/proptest_predicates.rs` |
| T12 | Ingest 集成测试（3 路 loader 全链路覆盖） | `src/ingest/mod.rs` | `tests/ingest_loaders.rs` |
| T13 | predicate_id + skeleton_group 单元测试与 8 谓词覆盖率 | `src/ingest/predicate_id.rs` | `tests/predicate_coverage.rs` |

主接缝：**硬编码迁移缝**（SQL / Config / Excel → UnifiedFact → RulePredicateIR → RuleSkeleton）。

## M-2 · DSL 编译校验核（T14–T16）

| task id | 标题 | 主要源文件 | 主要测试 |
|---------|------|------------|----------|
| T14 | DSL grammar 定义与关键字计数 assertion | `src/dsl/{grammar,keywords,parser}.rs` | `tests/dsl_grammar.rs` |
| T15 | DSL parser + DslAst + 类型/枚举校验 | `src/dsl/{ast,check_type}.rs` | `tests/dsl_type_check.rs` |
| T16 | 时间窗校验 + 证据引用校验 + DslError 统一 | `src/dsl/{check_time,check_evidence,errors}.rs` | `tests/dsl_validate.rs` |

主接缝：**DSL 编译校验缝**（`.dsl` 文本 → DslAst → 4 道校验 → DslError 列表）。

## M-3 · 回放与 benchmark（T17–T21）

| task id | 标题 | 主要源文件 | 主要测试 |
|---------|------|------------|----------|
| T17 | ReplayEvent + 1,000+ 合成事件生成器 | `src/replay/{event,event_gen}.rs` | `tests/event_gen.rs` |
| T18 | Original runner（mock 原 SQL / if-else 执行器） | `src/replay/original_runner.rs` | `tests/original_runner.rs` |
| T19 | DSL runner（DSL → 可执行谓词）+ 分类 Agree / Differ / Unmapped | `src/replay/{dsl_runner,classify}.rs` | `tests/replay_classify.rs` |
| T20 | Baseline 朴素文本匹配对照 | `src/replay/baseline.rs` | `tests/baseline.rs` |
| T21 | Benchmark 报告（JSON + Markdown 模板） | `src/replay/benchmark.rs` | `tests/benchmark.rs` |

主接缝：**回放与差异对照缝**（合成事件 → OriginalRunner + DslRunner → 三档分类 + benchmark）。

## M-4 · 审计与人工闭环（T22–T25）

| task id | 标题 | 主要源文件 | 主要测试 |
|---------|------|------------|----------|
| T22 | SM3 文件指纹 + manifest.json | `src/audit/{sm3_manifest,manifest}.rs` | `tests/sm3_manifest.rs` |
| T23 | Deterministic diff（原 SQL / Config / Excel → DSL 译文对比） | `src/audit/diff.rs` | `tests/diff.rs` |
| T24 | 双签核草稿（信息科 / 临床药师 + 副院长可选） | `src/audit/sign_off.rs` | `tests/sign_off.rs` |
| T25 | ZIP 飞检包 + verify 子命令 | `src/audit/{zip_bundle,verify}.rs` | `tests/zip_bundle.rs` |

主接缝：**审计信任源缝**（DSL + manifest + diff + sign_off → ZIP → verify）。

## M-5 · 输出与 CLI（T26–T28）

| task id | 标题 | 主要源文件 | 主要测试 |
|---------|------|------------|----------|
| T26 | CLI 主线子命令（distill / validate / replay / diff / sign-off / verify）+ 退出码 | `src/cli/{mod,exit,main}.rs` | `tests/cli_e2e.rs` |
| T27 | 自然语言描述模板（无 LLM，纯模板确定性） | `src/output/natural.rs` | `tests/natural.rs` |
| T28 | JSON / Markdown 输出格式化器 + 退出码对照 | `src/output/{json_format,markdown_format}.rs` | `tests/output_format.rs` |

主接缝：**输出形态缝**（Rust 结构体 → serde → JSON / Markdown 模板 + CLI 退出码）。

## M-6 · 产品化收口（T29–T40）

| task id | 标题 | 主要源文件 | 主要测试 |
|---------|------|------------|----------|
| T29 | 配置层（.env.example + config.toml + 严格度档位） | `src/cli/config.rs` | `tests/config.rs` |
| T30 | 文档（INSTALL.md + CONTRACT.md + 模块对照表） | `docs/INSTALL.md` + `docs/CONTRACT.md` + `docs/MODULES.md` + `docs/NEWS_SEED_TRACEABILITY.md` | `tests/docs_check.rs` |
| T31 | 离线 demo fixture + scripts/run_sample.sh | `fixtures/sample.{sql,py,xlsx}` + `scripts/run_sample.sh` | `tests/demo_e2e.rs` |
| T32 | README demo 区块固化 + 4 机制段对照 NEWS_SEED | `README.md` + `docs/demo.md` | `tests/readme_check.rs` |
| T33 | 端到端冒烟测试 + ban-list 自检 | `tests/smoke_e2e.rs` + `tests/ban_list_check.rs` | — |
| T34 | 性能与确定性 benchmark | `src/replay/perf.rs` | `tests/perf.rs` |
| T35 | 证据引用完整性 + 4 维矩阵生成 | `src/output/evidence_matrix.rs` | `tests/evidence_matrix.rs` |
| T36 | Vendor-adapter 抽象层（mock） | `src/vendor/mod.rs` | `tests/vendor_mock.rs` |
| T37 | DSL 错误代码参考手册 + docs/ERROR_CODES.md | `src/dsl/error_codes.rs` + `docs/ERROR_CODES.md` | `tests/error_codes.rs` |
| T38 | Manifest schema + JSON Schema 校验 | `schemas/*.schema.json` | `tests/schema_check.rs` |
| T39 | Final smoke test + 全链路回归（多 fixture） | `tests/final_smoke.rs` | — |
| T40 | 发布前清理（最后任务） | — | `tests/cleanup_check.rs` |

主接缝：**产品化缝**（CLI → 文档 / demo / 配置 / 性能 / 厂商 hints → 飞检 ZIP）。

## 子模块与目录映射

```
src/
├── ingest/      M-1 T02-T13：SQL/Config/Excel loader + IR + predicate + skeleton
├── domain/      M-1 T06-T10：drug_class / doctor_level / precondition / predicate / rule_skeleton / unmapped
├── dsl/         M-2 T14-T16：grammar / keywords / parser / ast / check_type/time/evidence / errors
├── replay/      M-3 T17-T21 + T34：event / event_gen / original_runner / dsl_runner / classify / baseline / benchmark / perf
├── audit/       M-4 T22-T25：sm3_manifest / manifest / diff / sign_off / zip_bundle / verify
├── cli/         M-5 T26 + M-6 T29：mod / main / exit / config / emit_skeletons / validate_cmd / replay_cmd / diff_cmd
├── output/      M-5 T27-T28 + M-6 T35：natural / json_format / markdown_format / evidence_matrix
└── vendor/      M-6 T36：mod / 厂商 adapter 抽象
```

## 更新约定

1. **新增 task 时**：在对应模块段补充一行；超出 6 模块时新增 M-7 段。
2. **删除 task 时**：删除对应行；保留归档记录（避免后人疑惑「为什么跳号」）。
3. **重命名文件时**：仅更新「主要源文件」列；不改模块归属。
4. **PR 模板**：当 `task.json` 改动 ≥3 条任务时，必须同步更新本文。

## 与 NEWS_SEED 4 机制对照

详见 `docs/NEWS_SEED_TRACEABILITY.md`：每个模块 → 4 机制（受限语法 / 确定性 validator / 域错误语义 / 系统信任源）的具体落点。