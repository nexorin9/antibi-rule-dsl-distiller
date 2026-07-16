# DSL 错误码参考手册

> 适用版本：antibi-rule-dsl-distiller v0.1.x（M-2 DSL 编译校验核 / T37 落地）
> 对应代码：`src/dsl/error_codes.rs`（`DslErrorCode` 枚举）
> 文档维护：与 `src/dsl/errors.rs` 中 `DslErrorKind` 同步

本文档列出 DSL 校验阶段可能抛出的 **6 类稳定错误码**。CLI `validate` 子命令的 stderr 输出与 `report.json` 错误项中的 `code` 字段均直接对应本文档章节；新增/修改错误码时**必须**同步修改本文档，并在 commit message 中标注 `error-codes:` 前缀。

## 稳定码表

| 错误码 | 中文标签 | DslErrorKind 变体 | 触发阶段 |
|--------|----------|--------------------|----------|
| DSL-E001 | 语法解析失败 | `ParseFailure` | parser |
| DSL-E002 | 枚举值不在白名单 | `UnknownEnumValue` | check_type |
| DSL-E003 | 时间窗越界 | `TimeOutOfRange` | check_time |
| DSL-E004 | 证据字段缺失 | `MissingEvidence` | check_evidence |
| DSL-E005 | 证据字段值为空 | `EmptyEvidenceValue` | check_evidence |
| DSL-E006 | 谓词语义歧义 | `AmbiguousPredicate` | check_type |

> **版本同步规则**：错误码仅追加不重用；删除某变体后旧码保留为「reserved（保留）」，禁止复用。
> 重大变化（语义 / 触发条件）通过 major.minor 版本号区分。

---

## DSL-E001 · 语法解析失败

- **触发条件**：peg parser 无法把 DSL 文本解析为 `DslAst`；常见于关键字错拼、括号不匹配、字符串引号未闭合、`when` / `then` / `evidence` 段缺失等。
- **典型 msg_zh 字样**：
  - `第 N 行：DSL 语法解析失败（<peg 内部消息>）`
- **修复建议**：
  1. 核对关键字白名单（≤20 个：`rule / when / and / or / not / in / in_class / in_subtype / level / doctor / drug / microbiology / pre_submitted / within_days / then / recommend / evidence / guideline_id / payer_doc / hash`），拼写错即改回。
  2. 核对括号 / 大括号 / 引号配对；尤其注意 `when` 子句后必须有 `then`。
  3. 字符串字面量必须用双引号 `"..."`，内部含双引号请改用单引号或拆字段。

---

## DSL-E002 · 枚举值不在白名单

- **触发条件**：`check_type` 阶段，`when` / `then` 子句中出现白名单外的枚举值。
- **字段范围**：`drug_class` / `drug_subtype` / `doctor_level` / `approval_level`。
- **典型 msg_zh 字样**：
  - `drug_class 字段值 FOO 不在白名单（允许值：CARBAPENEM, GLYCOPEPTIDE, ...）`
- **修复建议**：
  1. 对照 `src/domain/drug_class.rs` 的 `DrugClass` 枚举（共 12+ 项）与 `src/domain/doctor_level.rs` 的 `DoctorLevel` 枚举（Resident / Attending / AssociateChief / Chief），将字段值改为合法枚举字面量。
  2. 大小写不敏感（`CARBAPENEM` / `carbapenem` / `CarbapenEM` 视为同一），但字面量必须**全词**命中。
  3. 若业务确实需要新枚举，先在 `domain/` 下加枚举变体并在 `docs/CONTRACT.md` 登记，再回到 DSL 引用。

---

## DSL-E003 · 时间窗越界

- **触发条件**：`check_time` 阶段，`when within_days N` 中 `N` 落在 `1..=365` 之外（含 0 与 366+）。
- **典型 msg_zh 字样**：
  - `第 N 行 time_window 字段：时间窗 999 天超出 1..=365 范围`
- **修复建议**：
  1. 将 `within_days` 调整为 `1..=365` 区间内的整数（推荐 1 / 3 / 7 / 14 / 30 / 90 / 180 / 365）。
  2. 若原规则语义需要「立即」或「永久」，用其它谓词（`microbiology pre_submitted` 等）替代时间窗，不要用 `within_days 0`。
  3. 若超过 365 天确有合规依据，需在 `src/domain/time_window.rs` 中调整 `TimeWindow::MAX_DAYS` 并同步 `docs/CONTRACT.md`。

---

## DSL-E004 · 证据字段缺失

- **触发条件**：`check_evidence` 阶段，`evidence:` 段同时缺失 `guideline_id` 与 `payer_doc` 之一都不存在。
- **典型 msg_zh 字样**：
  - `evidence 段缺少必填字段 guideline_id（需至少含 guideline_id / payer_doc 之一）`
  - `evidence 段缺少必填字段 payer_doc（需至少含 guideline_id / payer_doc 之一）`
- **修复建议**：
  1. 在 `evidence:` 段补 `guideline_id="<指南编号>"`（院内/学会指南）或 `payer_doc="<医保文件号>"`（医保支付限制），至少补一个。
  2. 编号从临床指南原文 / 医保正式发文处获取；不要使用内部口语化简称。
  3. 若规则同时涉及医院与医保两侧（如「医保限定 + 院内审批」），两个字段都建议补全。

---

## DSL-E005 · 证据字段值为空

- **触发条件**：`check_evidence` 阶段，`evidence:` 段存在 `guideline_id` / `payer_doc` 但值为空串或纯空白（trim 后为 `""`）。
- **典型 msg_zh 字样**：
  - `evidence 字段 guideline_id 值为空，禁止下发`
  - `evidence 字段 payer_doc 值为空，禁止下发`
- **修复建议**：
  1. 把空字符串/纯空白字符串替换为真实编号（参见 DSL-E004 修复建议 2）。
  2. 严格模式下 `approval_level` / `evidence_level` 等扩展字段同样会触发 DSL-E005，**禁止**留空占位；如无对应信息请直接删除字段。

---

## DSL-E006 · 谓词语义歧义

- **触发条件**：`check_type` 阶段，同一字符串字面量命中多个 `predicate_kind`（如某字符串既像药物名又像科室缩写）。
- **典型 msg_zh 字样**：
  - `<field> 字段值 <X> 命中多个谓词语义：<candidates>`
- **修复建议**：
  1. 改写为更精确的字段：在 `drug` / `doctor` / `microbiology` 之一里使用不会被另一谓词误识别的字面量。
  2. 若领域确需保留同一字符串用于多场景，请在 `src/domain/predicate.rs` 的 `RulePredicateIR` 构造路径里给该字面量显式打 `predicate_kind` 标签，回避歧义匹配。

---

## CLI 输出格式

`validate` 子命令出错时，每条错误在 stderr 打一行：

```
DSL-Exxx 第 N 行 [字段 X]: <msg_zh>
```

示例：

```
[validate] 共 1 条错误：
  DSL-E003 第 3 行 time_window 字段: 时间窗 999 天超出 1..=365 范围
```

`report.json` 中每条错误额外含 `kind`（snake_case 标签）与完整 msg_zh 字段，**禁止**删改。

## 同步与守护

- **修改入口**：`src/dsl/error_codes.rs` 内的 `DslErrorCode` 与 `code_for_kind`；任何新加 `DslErrorKind` 变体必须在此处追加对应 code，否则 CI 失败。
- **CI 守护**：`tests/error_codes.rs` 用 grep 校验 `docs/ERROR_CODES.md` 与 `src/dsl/check_*.rs` 中的中文错误信息**一字不差**；不达即拒绝合并。
- **版本变化**：错误码新增 → minor；错误码语义变化 → major；错误码删除 → 不允许（仅可标记 reserved）。
