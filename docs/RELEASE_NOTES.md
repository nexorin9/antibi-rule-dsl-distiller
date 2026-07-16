# Release Notes · antibi-rule-dsl-distiller

> 本文档是 **Phase 4 末段**（T33 / T40）的发布前对接材料，用于让飞检 /
> 内审 / CI 管理员一眼看清本工具与邻近 round 项目在「接缝」上的差异。
>
> 工具定位：**把现网 HIS / 合理用药系统中硬编码的抗菌药物规则反向蒸馏为
> 受限、可审计、可版本化的 DSL 资产**——不替代临床药师 / 信息科工程师
> 的最终签核，只把硬编码规则「请出黑盒」，落到能 diff / 能签 / 能归档
> 的明文资产里。
>
> 与 memory 中三个邻近项目的对比与本轮 ban-list 守护是本文重点。

## 1. 范围与边界（先重申）

本工具的硬边界（在 `CLAUDE.md` 与 `README.md` 中已三处声明）：

1. **不连生产**——不连 HIS / LIS / EMR / 医保平台；只读本地脱敏
   fixture；不向生产写入任何规则。
2. **不下诊断 / 不替代签核**——所有规则描述以「抽取候选 / 编译校验
   / 双签核草稿」收尾；签字栏永远留空。
3. **不调 LLM 作主路径**——主计算路径是 tree-sitter SQL / 手写
   tokenizer / 受限 DSL grammar + 类型校验；LLM 仅在
   `output::natural.rs` 留 `cfg(feature = "llm")` stub，默认编译时
   不展开。
4. **不静默丢弃边界节点**——动态 SQL / 黑盒 / 合并公式 / 歧义
   谓词全部落到 `unmapped.json`，由人工复核。

## 2. 与邻近三个 round 项目的接缝差异

| 维度 | pharmarule-fixture-regression (round_068) | rx-policy-station (round_002) | antibiotic-rule-fleet (round_005) | **本工具（round_072）** |
|------|-----------------------------------------|-------------------------------|----------------------------------|------------------------|
| **核心目标** | 规则上线前 fixture 回归 + SM3 重放审计包 | 临床药师规则自配置中间件（强类型配置台 + Git-like 版本化） | 医联体抗菌药规则协同（中心配置台 → MQTT/HTTPS 分发到成员院） | **硬编码规则反向蒸馏为 DSL 资产**（从现网抽取出受限、可审计规则） |
| **数据流向** | 已结构化规则 → fixture → 双版本差集 | 临床药师编辑 → 配置台 → 发布到 HIS | 中心配置 → 异构 HIS 适配层（HL7 v2 / FHIR） | **现网 SQL / Config / Excel → 谓词 IR → DSL grammar → 编译校验** |
| **主路径是否调 LLM** | 否（确定性比对） | 否（强类型规则 + Git diff） | 否（MQTT + 适配层） | **否**（确定性谓词识别 + 受限 DSL validator） |
| **技术栈** | Go 单 binary CLI | TypeScript + Fastify + PostgreSQL + React | TypeScript + Fastify + PostgreSQL + MQTT / NB-IoT | **Rust 单 binary CLI**（Cargo + tree-sitter + calamine + sm3 + zip） |
| **目标岗位** | 信息科 / 医保办联合岗（规则维护工程师） | 临床药师 | 医联体中心规则管理员 + 成员院信息科 | **信息科工程师（抽取）+ 临床药师（复核语义）+ 临床药师 / 医保办（最终签核）** |
| **触发场景** | 规则 PR 门禁 / 申诉倒查 / 飞检 | 规则新增 / 修订 → 一键发布到 HIS | 中心规则变更 → 多院下发 | **硬编码迁移（SQL / Config / Excel → DSL 资产）+ 二级医院 Excel 编译核（对照）** |
| **主输出形态** | fixture 回归报告 + SM3 ZIP 包 | 配置台页面 + Git-like 版本化对象 | 中心 → 卫星院配置分发包 | **DSL 文件 + 自然语言描述 + manifest + SM3 ZIP + 双签核草稿（md + pdf）** |
| **是否替代人工签核** | 否（只回归） | 否（临床药师最终签核） | 否（双签核） | **否**（双签核草稿签字栏永远留空） |
| **是否连生产** | 否（fixture 离线） | 是（但有发布前 review） | 是（MQTT 主通道） | **否**（完全离线） |

### 2.1 接缝区别一句话总结

- **vs pharmarule-fixture-regression**：pharmarule-fixture-regression 关注
  **已结构化规则的回归**，本工具关注 **从未结构化硬编码（SQL /
  Config / Excel）反向抽取**。前者输入是规则 JSON，后者输入是 SQL
  存储过程 / Python if-else / Excel 五列阈值表。
- **vs rx-policy-station**：rx-policy-station 是 **临床药师面向未来**
  的强类型编辑台，本工具是 **信息科面向过去** 的反向蒸馏工具。前者
  是「让临床药师拥有规则所有权」，后者是「把规则所有权从硬代码中
  拿回来」。两者的衔接点是：distiller 输出的 DSL 文件可作为
  policy-station 的导入源（这一衔接是 Phase 4 末段 T33 / T40 之外的
  未来工作，不在本轮范围）。
- **vs antibiotic-rule-fleet**：antibiotic-rule-fleet 是 **跨院下发**
  的协同管控平台（多医院 / MQTT / 异构适配），本工具是 **单院 /
  离线** 的本地反向蒸馏器。前者解决「多个 HIS 同步」，后者解决
  「一个 HIS 内的硬编码规则抢救」。

## 3. Ban-list 自检（T33 · step 3）

下列模板在本项目邻近 round 中已被显式 ban；本轮通过
`tests/ban_list_check.rs` 守护它们不在本项目主路径上重新出现。

| Ban 模式 | 为何与本项目接缝不同 |
|----------|---------------------|
| **投诉文本分类**（patient complaint → LLM → 类别标签） | 本项目主输入是硬编码 SQL / Config / Excel，不是患者投诉文本；不调 LLM 做分类 |
| **BM25 / 向量证据清单**（embedding 检索 → 长报告） | 本项目主输出是 DSL 文件 + manifest，不是「证据清单」长报告 |
| **医保财务差异台账**（HIS vs 医保平台财务对账） | 本项目处理的是**规则语义层**而非财务字段；不输出财务差异台账 |
| **日志 → LLM → 分类 → 长报告**（接口报错日志送 LLM） | 本项目主路径是确定性谓词识别，不把日志送 LLM |
| **CSV → 规则 → 静态 HTML**（脚本读 CSV 出 HTML 报表） | 本项目输出 JSON / Markdown / DSL / PDF（双签核草稿），不出静态 HTML |

ban-list 由 `tests/ban_list_check.rs::no_banned_patterns_in_src_tests_docs`
与 `llm_feature_flag_stays_off_in_default_build` /
`src_natural_does_not_call_llm_by_default` 三条测试守护。

## 4. 端到端冒烟链路（T33 · step 1）

`tests/smoke_e2e.rs` 串起全链路，无需依赖 cargo binary：

| 段 | 模块 API | 必落产物 |
|----|---------|---------|
| 1 | `cli::emit_skeletons::run` | `skeletons.json` + `unmapped.json` |
| 2 | `dsl::validate_file` | `validate_report.json`（4 道校验全通过） |
| 3 | `replay::run_benchmark` | `BenchmarkReport`（coverage_pct ∈ [0,1]） |
| 4 | `audit::write_manifest` + `pack_bundle` + `verify_zip` | `manifest.json` + `antibi-rule-*.zip` + verify OK |

回归断言：

- 全链路产物数 **≥ 4**；
- unmapped 节点**不静默丢弃**（edge fixture 含 DYNAMIC_SQL）；
- 空 dsl_dir 时 audit 段返回中文错误而非 panic（CLI 退出码 4 路径）。

## 5. fixture 覆盖（T33 · step 5）

`fixtures/` 下保留 **30+ 段脱敏样本**，覆盖下列路径：

| 路径类型 | fixture 示例 | 覆盖任务 |
|---------|------------|---------|
| **正常路径** | `sample.sql` / `sample.py` / `sample.xlsx` | T02–T04 / T31 |
| **集成混合** | `integration/mixed/{sql,py,xlsx}` | T05 / T12 |
| **谓词覆盖** | `predicates/{sql,excel}_{drug,doctor,micro,time}.*` | T07 / T08 / T13 |
| **边界（动态 SQL）** | `edge/dynamic.sql` | T10 / T11 |
| **边界（合并公式 Excel）** | `edge/formula.xlsx` | T10 / T11 |
| **边界（歧义谓词）** | `edge/ambiguous.py` | T10 / T11 |
| **语法错 / 类型错 / 时间窗错 / 证据错** | T15–T16 测试内联 fixture | T15 / T16 / T37 |
| **黑盒节点** | `skeleton_group/dynamic.sql` | T09 / T10 |
| **回放事件** | `replay/events_{1k,200,200_array}.json` | T17 / T20 / T21 / T34 |

合计 ≥ 12 条 fixture 已远超任务要求。

## 6. feature flag 守护（T33 · step 6）

- `Cargo.toml` 显式声明 `default = []`，**默认编译不启用任何 feature**；
- `src/output/natural.rs` 中 LLM 扩展走 `cfg(feature = "llm")`，
  default build 下不展开；
- `tests/ban_list_check.rs::llm_feature_flag_stays_off_in_default_build`
  与 `src_natural_does_not_call_llm_by_default` 双锁；
- `Cargo.toml` 不引入 `openai` / `anthropic` / `langchain` / `reqwest`
  等 LLM / 网络依赖；
- CI 脚本（`scripts/run_sample.sh`）默认不传 `--features llm`。

## 7. 与 Phase 4 其他段的衔接

- **vs T32 README 固化**：T32 已固化「## 离线 demo」区块与
  `tests/readme_check.rs`；本文档补齐「## 与邻近项目接缝区别」与
  「## Ban-list 自检」段，与 README 「## 不做什么（明确边界）」段
  呼应。
- **vs T34 perf**：T34 在 1k 事件上固化 P50 / P95 性能基线；本文
  不写绝对数值（CI 环境差异大）。
- **vs T35 evidence matrix**：T35 的「冲突不自动裁定」边界在本文
  「## 1 范围与边界」段重申。
- **vs T36 vendor-adapter**：T36 留 MockAdapter，本文档不展开
  （vendor-adapter 描述见 src/vendor/mod.rs 注释）。
- **vs T37 error codes**：T37 固化的 6 类错误码 DSL-E001..E006 在
  docs/CONTRACT.md 已落表；本文仅交叉引用，不重复抄录。
- **vs T38 JSON Schema**：T38 的 3 套 schema 与本文档的产物清单
  1:1 对应。
- **vs T39 final smoke**：T39 在 4 套 fixture 上跑端到端 smoke；
  本文档的 §4 是 T39 子集（module API 路径，不依赖 binary）。
- **vs T40 cleanup**：T40 的发布前清理是本文档存在的工程意义——
  本文档作为飞检材料 ZIP 的一部分落地后，再由 T40 兜底清理
  运行数据。

## 8. 已知限制 / 边界声明

- 本工具是 **离线 / 离线重放** 类工具，不连生产 HIS / LIS / EMR /
  医保；任何「接入生产」的承诺都不在本工具范围内。
- 主路径**不调 LLM**；仅 `cfg(feature = "llm")` stub 留扩展入口，
  默认编译不展开；调用方若启用 llm feature，请自行评估 LLM 输出
  的可解释性 / 可重放性风险。
- DSL grammar 关键字硬上限 **20**（`src/dsl/keywords.rs` 编译期
  assertion）；超出需先调整 KEYWORDS 数组并同步 README 与
  docs/ERROR_CODES.md。
- 输出 DSL 文件**不直接下发**到任何生产系统；双签核草稿**永远
  留签字栏**，由临床药师 / 信息科工程师 / 医保办人工签核。

---

*本文档由 T33 固化，作为 Phase 4 末段（→T40）发布前最后一组对
接材料之一。配套测试 `tests/smoke_e2e.rs` 与 `tests/ban_list_check.rs`
默认在 `cargo test --all` 中运行。*