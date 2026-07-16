# NEWS_SEED 机制对照矩阵

> 重申 `spec.md`「新闻对照」矩阵，让读者一眼能看到 **模块 → task → 4 机制** 的具体落点。
> 对应 NEWS_SEED 锚点：**DSLs Enable Reliable Use of LLMs**。
> 4 机制：**受限语法** / **确定性 validator** / **域语言错误** / **作为系统信任源**。

## 1. 新闻原文机制（抽象层）

| 编号 | 机制 | 一句话解释 |
|------|------|-----------|
| M-S1 | 受限语法 | DSL 关键字严格受控；表达力受限换取可分析性 |
| M-S2 | 确定性 validator | 解析 / 类型 / 域约束全部走规则引擎，不调 LLM |
| M-S3 | 域语言错误 | 错误信息用域术语 + 中文一句话，不暴露内部 stack |
| M-S4 | 系统信任源 | 输出可被 hash / 签名 / 版本化，作为下游系统输入 |

## 2. 模块 → 机制落点矩阵

| 模块 | M-S1 受限语法 | M-S2 确定性 validator | M-S3 域语言错误 | M-S4 信任源 |
|------|--------------|------------------------|------------------|--------------|
| M-1 反迁移核 | 不直接涉及；输出 RuleSkeleton 用统一 IR 表达 | RuleSkeleton 不跑 LLM；谓词识别走 token + 字面量匹配 | UnmappedNote.hint_zh ≥ 8 汉字 + reason_enum 分类 | source_anchor 保留行号 / 文件 / 原始文本；为后续 M-4 提供证据链 |
| M-2 DSL 编译校验核 | `src/dsl/keywords.rs::KEYWORDS ≤ 20` 编译期 assertion | `check_type`（枚举白名单）+ `check_time`（1..=365）+ `check_evidence`（必填）+ parser 走 peg | `DslError { kind, line, col, field, msg_zh }` 6 类错误码 | DslAst + error 行号可被 M-4 manifest 引用 |
| M-3 回放与 benchmark | DslRunner 编译自 DslAst，不接受 free-form 字符串 | OriginalRunner + DslRunner 全部确定性求值；rand 0.8 + 固定 seed | BenchmarkReport Markdown 表头中文；column 名不含英文 | fingerprint 字段；sample_diff_ids 便于审计 |
| M-4 审计与人工闭环 | manifest schema 字段固定；不引入自由文本字段 | SM3 + SHA-256 双指纹；line_diff LCS 自实现；不调外部 diff 库 | SignOffDraft 含中文 summary；signers 角色明确 | manifest.json + antibi-rule-<date>.zip + verify 子命令 |
| M-5 输出与 CLI | 自然语言模板 5 分支；不允许 LLM 生成 free-form 文本 | JSON Schema 严格；Markdown 模板固化；退出码 0..5 固定 | 中文 Usage / Options / 中文错误 | CLI 退出码 + 中文 stdout；audit trail 完整 |
| M-6 产品化收口 | `.env.example` 仅注释；`config.toml.default` 含关键字白名单 | strict / default / loose 三档严格度；strict 校验 evidence 完整性 | docs 全部中文；CLI --help 中文 | docs/INSTALL.md / CONTRACT.md / MODULES.md / ERROR_CODES.md / NEWS_SEED_TRACEABILITY.md 形成版本化文档链 |

## 3. task → 机制落点

### 3.1 M-S1（受限语法）

| task id | 落点 |
|---------|------|
| T14 | `src/dsl/keywords.rs::KEYWORDS ≤ 20`；编译期 `assert!` 阻断超限提交 |
| T15 | `WhenExpr` / `ThenEffect` 枚举闭合；无 free-form text 流入 |
| T16 | evidence 字段必填校验 → DSL 不可省略证据 |
| T27 | 自然语言 5 模板分支；模板内嵌 field placeholder |
| T29 | `config.toml.default` 关键字白名单段 |
| T38 | JSON Schema 严格；description 字段中文 |

### 3.2 M-S2（确定性 validator）

| task id | 落点 |
|---------|------|
| T06–T10 | RulePredicateIR 识别走字面量匹配 + token；不调 LLM |
| T15 | `check_type` 枚举白名单 |
| T16 | `check_time`（1..=365）+ `check_evidence`（必填） |
| T17 | `rand 0.8 + 固定 seed` 合成事件 |
| T18 | OriginalRunner 模拟执行；不调外部库 |
| T19 | DslRunner trait 化 + 三档分类 |
| T20 | baseline 朴素字符串包含；不调 LLM |
| T21 | BenchmarkReport 字段固定 |
| T23 | `line_diff` 自实现 LCS；确定性 hash |
| T25 | `verify` 重算 SM3 比对；字节级确定性 |
| T34 | 5 轮 hash 完全一致；性能与逻辑分离 |
| T38 | jsonschema crate 校验产物格式 |
| T29 | strict 模式额外校验 evidence 完整性 |

### 3.3 M-S3（域语言错误）

| task id | 落点 |
|---------|------|
| T02–T04 | SqlParseError / ConfigParseError / ExcelParseError 带行号 + 中文 |
| T10 | UnmappedReason 枚举 + hint_zh ≥ 8 汉字 |
| T15 | DslError.msg_zh：「drug_class 字段值 X 不在白名单」 |
| T16 | DslErrorKind 6 类（详见 `docs/ERROR_CODES.md`） |
| T21 | BenchmarkReport 中文 Markdown 表头；column 名不含英文 |
| T24 | SignOffDraft 含中文 summary；签字行留空 |
| T26 | CLI --help 中文；退出码 + 中文 stderr |
| T37 | DSL-E001..E006 错误码 → 中文触发条件 + 修复建议 |

### 3.4 M-S4（系统信任源）

| task id | 落点 |
|---------|------|
| T05 | SourceAnchor 统一接口；任何 IR 都可追溯到原始文件 + 行号 |
| T11 | SkeletonReport 含 fingerprint；确定性 hash |
| T22 | SM3 + SHA-256 双指纹；manifest 含 operator / created_at / version |
| T23 | 字节级确定性 diff；diff 输出可重放 |
| T24 | 双签核草稿（信息科 + 临床药师；副院长可选） |
| T25 | `antibi-rule-<date>.zip` 飞检包；`verify` 子命令重算 SM3 |
| T38 | schemas/*.schema.json + jsonschema 自检 |
| T29 | `--operator <name>` 注入 manifest operator 字段 |

## 4. 与 memory 的差异点

相对近期 memory 中 `pharmarule-fixture-regression` / `rx-policy-station` / `antibiotic-rule-fleet` 的接缝区别：

| 项目 | 接缝 | 与本工具区别 |
|------|------|--------------|
| pharmarule-fixture-regression | 规则引擎回放 + 单元测试 | 本工具是「反向蒸馏」（从硬编码反推 DSL）而非「正向引擎」；新增 M-2 DSL 编译校验 + M-4 审计信任源 |
| rx-policy-station | 处方点评 + 政策红线 | 本工具不输出诊断 / 治疗建议；走 DSL 编译校验而非 LLM 判读；保留原始 source_anchor 作为证据链 |
| antibiotic-rule-fleet | 抗菌药规则集维护 | 本工具面对的是**硬编码暗规则**，目标是把 SQL/Python/Excel 反向抽出为可版本化 DSL，而非直接管理规则集；产出 audit ZIP 是新增信任源 |

## 5. 自检问题（开发者 / 评审者）

1. **本工具是否真的「受限」？**——答：`KEYWORDS.len() <= 20` 编译期 assertion + peg grammar 不允许其他 token。
2. **是否真的「确定性」？**——答：5 轮 hash 完全一致；baseline 朴素匹配；不调 LLM。
3. **是否真的「域语言」？**——答：6 类 DslErrorKind；中文 msg_zh；不暴露 Rust 类型名。
4. **是否真的「信任源」？**——答：SM3 + SHA-256 双指纹 + manifest + ZIP + verify。

## 6. 与 README.md 的关系

README.md 的「与 NEWS_SEED 机制对照」段是本文的摘要版；本文是完整矩阵与落点对照。两者**不重复**——README 强调营销叙事，本文强调工程落点。