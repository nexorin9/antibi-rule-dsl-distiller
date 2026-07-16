# antibi-rule-dsl-distiller

> 把现网 HIS / 合理用药系统中硬编码的抗菌药物规则反向蒸馏为受限、可审计、可版本化的 DSL 资产。

[![License: MIT](https://img.shields.io/badge/License-MIT-yellow.svg)](LICENSE)
[![Rust](https://img.shields.io/badge/rust-1.96%2B-orange.svg)](https://www.rust-lang.org)

## 项目目标

医院 HIS / 合理用药系统中存在大量**硬编码**的抗菌药物规则：SQL 存储过程、Python/JS if-else 配置、Excel 5 列表阈值等。这些规则**分散、难审计、难版本化**，在等级评审、医保飞检、临床药师复核场景中几乎是「看不见的角落」。

本工具的目标是把这些**暗规则**显式抽出为：

1. **受限 DSL** —— 关键字严格 ≤20，可被临床药师读懂；
2. **自然语言描述** —— 一句话讲清「在 X 条件下要求 Y」；
3. **与原实现的确定性 diff** —— 任何改动都有行号级证据；
4. **SM3 / SHA-256 双指纹 + 双签核草稿** —— 可作为审计与版本化的信任源。

整套机制对应 `NEWS_SEED.md` 中「DSLs Enable Reliable Use of LLMs」一文的 4 个核心命题：**受限语法 / 确定性 validator / 域语言错误 / 作为系统信任源**。

## 触发场景

| 岗位 | 时刻 | 卡点 |
|------|------|------|
| 信息科工程师 | 飞检 / 内部审计准备 | 现网规则散落在 SQL/Python/Excel 中，无法 30 分钟内列出全部硬编码规则 |
| 临床药师 | 规则生效前复核 | 新规则从分散脚本里拼出，缺证据链与版本化标识 |
| 医保办 | 申诉材料起草 | 缺少「规则究竟怎么写的」与「上次评审时它是怎么写的」之间的 diff |
| 医务科 | 等级评审自查 | 无法快速给出「当前在跑的合理用药规则全集 + 来源 + 负责人」 |

## MVP 验收故事

> 信息科工程师选定一段脱敏 SQL 存储过程或 Python if-else 配置或 Excel 5 列表阈值表，
> 运行 `distill` 子命令后输出可版本化 DSL（≤20 关键字）+ 自然语言描述 +
> 与原代码 diff + SM3 指纹 + 双签核草稿；
> `clinical_pharmacist` 复核语义、`info_sec` 复核规则来源；
> 通过 = 三档报告（`agree / differ / unmapped`）可读、`unmapped` 不被静默丢弃、
> 所有错误以「行号 + 单元格 + 字段 + 中文一句话」形态呈现，
> 离线 1 分钟内可在信息科工位跑通。

**安全边界**：禁止输出诊断 / 治疗建议，禁止自动下发或写入生产。

## 命令清单

| 子命令 | 作用 | MVP 阶段 |
|--------|------|----------|
| `distill` | 反向蒸馏硬编码规则，输出 DSL + 证据 | Phase 3c |
| `validate` | 对 DSL 做语法 / 类型 / 时间窗 / 证据校验 | Phase 3c |
| `replay` | 用合成事件流跑原实现 vs DSL，给出三档分类 | Phase 3c |
| `diff` | 原 SQL/Config/Excel 锚点行与新 DSL 译文做行级 diff | Phase 3c |
| `sign-off` | 生成双签核草稿（信息科 + 临床药师） | Phase 3c |
| `verify` | 对打包 ZIP 重算 SM3，比对完整性 | Phase 3c |

当前骨架（task id=1）仅实现 `--version`；其余子命令在后续 task 中逐项接入。

## 目录结构

```
antibi-rule-dsl-distiller/
├── Cargo.toml                  # 依赖锁定（最低版本）
├── .gitignore                  # 排除运行时数据 / 构建产物
├── README.md                   # 本文件
├── qrcode.jpg                  # 公众号二维码
├── src/
│   ├── main.rs                 # clap 骨架入口
│   ├── ingest/                 # SQL / Config / Excel loader (T02-T05)
│   ├── domain/                 # 临床域枚举与谓词 (T06-T10)
│   ├── dsl/                    # 受限 DSL grammar + 校验 (T14-T16)
│   ├── replay/                 # 事件生成 + runner + benchmark (T17-T21)
│   ├── audit/                  # SM3 manifest + diff + sign-off + zip (T22-T25)
│   ├── cli/                    # 六条子命令统一退出码 (T26)
│   ├── output/                 # 自然语言 + JSON / Markdown 格式器 (T27-T28)
│   └── vendor/                 # 厂商 adapter 抽象层 mock (T36)
├── tests/                      # 单元 + 集成 + 端到端
├── fixtures/                   # 脱敏 SQL/Config/Excel/事件样本
├── docs/
│   ├── demo.md                 # demo 复刻入口
│   ├── INSTALL.md              # 中文安装指引
│   ├── CONTRACT.md             # CLI / JSON Schema / 错误码
│   └── ERROR_CODES.md          # DslErrorKind → 稳定错误码
└── scripts/
    └── run_sample.sh           # 一行命令跑通 demo
```

## 输入 / 输出契约

**输入**：

- `.sql`  —— 现网存储过程片段（脱敏）
- `.py` / `.js` —— 配置中的 if-else 判定
- `.xlsx` —— 5 列表阈值（含合并单元格 / 公式可识别）
- `.dsl` —— 受限规则草案（手工或上一个版本）
- `events_*.json` —— 合成回放事件流

**输出**：

- `dist/rules/*.dsl` —— 受限 DSL 资产（≤20 关键字）
- `dist/rules/*.natural.md` —— 中文一句话规则说明
- `dist/skeletons.json` —— 反迁移得到的规则骨架
- `dist/unmapped.json` —— 未归类节点与原因（不静默丢弃）
- `dist/diffs/*.diff` —— 原实现 vs DSL 行级 diff
- `dist/report.json` / `report.md` —— benchmark 三档计数
- `dist/antibi-rule-<date>.zip` —— 飞检审计包（含 manifest 与 SM3）

## 与 NEWS_SEED 机制对照

> 对应 NEWS_SEED 锚点：**DSLs Enable Reliable Use of LLMs**。
> 4 机制：**受限语法** / **确定性 validator** / **域语言错误** / **系统信任源**。
> 完整矩阵与 task 落点见 `docs/NEWS_SEED_TRACEABILITY.md`。

| NEWS_SEED 命题 | 编号 | 本工具对应实现 |
|----------------|------|----------------|
| 受限语法 | M-S1 | DSL grammar 关键字严格 ≤20，`pub const KEYWORDS: [&str; 20]` 编译期 assertion；peg 语法不允许其他 token |
| 确定性 validator | M-S2 | `check_type`（枚举白名单）+ `check_time`（1..=365）+ `check_evidence`（必填）+ `rand 0.8 + 固定 seed` 合成事件 |
| 域语言错误 | M-S3 | `DslError { kind, line, col, field, msg_zh }`，6 类错误码 `DSL-E001..E006`，中文错误一句话 |
| 系统信任源 | M-S4 | `manifest.json` + SM3 / SHA-256 双指纹 + 双签核草稿 + `antibi-rule-<date>.zip` 飞检包 + `verify` 子命令 |

## 离线 demo

> 目标：在信息科工位上、**不连任何生产 HIS / LIS / EMR / 医保接口**的前提下，
> 30 秒内跑通一条硬编码抗菌药物规则的反向蒸馏全链路；
> 产物全部落本地磁盘，可直接打包给评审 / 飞检组。

### 一行命令

```sh
./scripts/run_sample.sh
```

也可以把运行产物放到临时目录（避免污染工作区）：

```sh
ANTIBI_RULE_DEMO_DIR=/tmp/antibi-rule-demo ./scripts/run_sample.sh
```

### 链路（7 步）

| 步骤 | 子命令 | 输入 | 产物 |
|------|--------|------|------|
| 1 | `distill` | `fixtures/sample.sql` + `sample.py` + `sample.xlsx` | `distill/skeletons.json` + `distill/unmapped.json` |
| 2 | 准备 DSL 规则副本 | `fixtures/demo_rules/demo-antibiotic-review.dsl` | `rules/demo-antibiotic-review.dsl` |
| 3 | `validate` | DSL 文件 | `validate/` 四道校验报告（parse / type / time / evidence） |
| 4 | `replay --bench` | `fixtures/replay/events_200.json` + 骨架 + DSL | `replay/report.json` + `replay/report.md`（200 条事件三档分类） |
| 5 | `diff` | 骨架 + DSL | `diffs/demo-antibiotic-review.diff`（行级 deterministic diff） |
| 6 | `sign-off` | DSL + manifest | `sign-off/draft.md` + `draft.pdf`（信息科 + 临床药师双签核草稿） |
| 7 | `verify` | `antibi-rule-demo.zip` | 字节级 SM3 / SHA-256 比对结果 |

### 预期产物清单

脚本默认把运行时数据写到被 `.gitignore` 排除的 `tmp/demo-run/`，并打印：

- `distill/skeletons.json`：三路输入的规则骨架（含 source_anchor 行号）；
- `distill/unmapped.json`：未归类节点与原因（动态 SQL / 黑盒 / 公式 / 歧义 4 类，**不被静默丢弃**）；
- `replay/report.json` + `replay/report.md`：200 条合成事件的 `agree / differ / unmapped` 三档回放报告；
- `diffs/demo-antibiotic-review.diff`：确定性行级差异；
- `sign-off/draft.md` + `sign-off/draft.pdf`：信息科工程师与临床药师空白双签核草稿；
- `antibi-rule-demo.zip`：含 `manifest.json`、DSL、diff、签核草稿与 `bundle.sha256` 的离线飞检包。

脚本末尾会显示「30 秒内跑通」并执行 `verify`；校验成功时输出「verify 通过」。

### 截图位（占位）

> 下图为占位文本，正式发布前由运营补图（建议：demo 终端截图 + DSL 与自然语言并排截图）。

```
[图占位 1] scripts/run_sample.sh 终端输出（30 秒内跑通 + 产物清单）
[图占位 2] demo-antibiotic-review.dsl 与 .natural.md 并排
[图占位 3] antibi-rule-demo.zip 在文件管理器中的展开
```

### 边界与不做的事

- demo 不依赖任何外网 / 真实生产接口；
- 事件与输入均为合成脱敏数据，不含患者标识；
- **不**输出任何诊断 / 治疗建议；
- **不**自动下发或写入生产 HIS / LIS / EMR；
- **不**替代临床药师 / 信息科工程师的人工签核；
- 规则中的动态 SQL / 黑盒 / 公式会进入 `unmapped.json`，**不被静默丢弃**。

## 不做什么（明确边界）

- **不**输出任何诊断 / 治疗建议；
- **不**自动下发或写入生产 HIS / LIS / EMR；
- **不**替代临床药师 / 信息科工程师的人工签核；
- **不**连真实医保 / 卫健委接口；
- **不**引入 LLM 作为主路径（仅在「自然语言模板分支」预留 stub）；
- **不**触碰真实患者数据（脱敏 fixture 起步）。

## 安装与运行

```sh
# 安装 Rust 工具链（推荐 rustup）
rustup default stable

# 构建 release 版本
cargo build --release

# 当前 task 仅提供 --version
./target/release/antibi-rule-dsl-distiller --version
# 期望输出：
# antibi-rule-dsl-distiller 0.1.0
# 把现网 HIS / 合理用药系统中硬编码的抗菌药物规则反向蒸馏为受限、可审计、可版本化的 DSL 资产
```

完整 demo 路径与子命令契约见 `docs/INSTALL.md` 与 `docs/CONTRACT.md`（在 task id=30 固化）。

## 许可

MIT License，详见 `LICENSE` 文件。

---

## 关注我们

欢迎扫码关注公众号，获取项目更新与交流加群：

![关注我们](qrcode.jpg)