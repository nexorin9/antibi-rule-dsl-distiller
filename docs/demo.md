# 离线 demo 复刻入口

`fixtures/` 中的 SQL、Python、Excel 都是脱敏合成样例，不连接生产 HIS / LIS / EMR / 医保接口。脚本会把三路输入抽取为规则骨架，再走验证、回放、diff、双签核与 ZIP 完整性核验。

> 与 `README.md` 的「## 离线 demo」段对应；本文是脚本与产物的工程视角补充。

## 一行命令

```sh
./scripts/run_sample.sh
```

也可以把运行产物放到临时目录：

```sh
ANTIBI_RULE_DEMO_DIR=/tmp/antibi-rule-demo ./scripts/run_sample.sh
```

## 链路（7 步）

| 步骤 | 子命令 | 输入 | 产物 |
|------|--------|------|------|
| 1 | `distill` | `fixtures/sample.sql` + `sample.py` + `sample.xlsx` | `distill/skeletons.json` + `distill/unmapped.json` |
| 2 | 准备 DSL 规则副本 | `fixtures/demo_rules/demo-antibiotic-review.dsl` | `rules/demo-antibiotic-review.dsl` |
| 3 | `validate` | DSL 文件 | `validate/` 四道校验报告（parse / type / time / evidence） |
| 4 | `replay --bench` | `fixtures/replay/events_200.json` + 骨架 + DSL | `replay/report.json` + `replay/report.md` |
| 5 | `diff` | 骨架 + DSL | `diffs/demo-antibiotic-review.diff` |
| 6 | `sign-off` | DSL + manifest | `sign-off/draft.md` + `sign-off/draft.pdf` |
| 7 | `verify` | `antibi-rule-demo.zip` | 字节级 SM3 / SHA-256 比对结果 |

## 预期产物清单

脚本默认把运行时数据写到被 `.gitignore` 排除的 `tmp/demo-run/`，并在末尾打印清单。成功时至少包含：

- `distill/skeletons.json`：三路输入的规则骨架（含 source_anchor 行号 / 列 / 文件路径）；
- `distill/unmapped.json`：未归类节点与原因（动态 SQL / 黑盒 / 公式 / 歧义 4 类，**不被静默丢弃**）；
- `replay/report.json` + `replay/report.md`：200 条合成事件的 `agree / differ / unmapped` 三档回放报告；
- `diffs/demo-antibiotic-review.diff`：确定性行级差异（含 source_anchor 备注）；
- `sign-off/draft.md` + `sign-off/draft.pdf`：信息科工程师与临床药师空白双签核草稿；
- `antibi-rule-demo.zip`：含 `manifest.json`、DSL、diff、签核草稿与 `bundle.sha256` 的离线飞检包。

脚本末尾会显示「30 秒内跑通」并执行 `verify`；校验成功时输出「verify 通过」。

## 30 秒跑通 sanity check

- 步骤 1–2（distill + 准备副本）：≤ 10 秒；
- 步骤 3–5（validate + replay + diff）：≤ 10 秒；
- 步骤 6–7（sign-off + verify）：≤ 10 秒；
- 总耗时（200 条事件、1 个 DSL 文件）：≤ 30 秒。

性能基线仅作 sanity check；正式 benchmark 见 `docs/PERFORMANCE.md`（在 T34 任务固化）。

## 当前可用命令

```sh
cargo build --release
./target/release/antibi-rule-dsl-distiller --version
```

预期输出：

```
antibi-rule-dsl-distiller 0.1.0
将现网 HIS / 合理用药系统中的硬编码抗菌药物规则反向蒸馏为受限、可审计、可版本化的 DSL 资产
```

## 约束

- demo 不依赖任何外网 / 真实生产接口；
- 事件与输入均为合成脱敏数据，不含患者标识；
- **不**输出诊断 / 治疗建议；
- **不**自动下发或写入生产 HIS / LIS / EMR；
- 规则中的动态 SQL / 黑盒字面量 / Excel 公式会进入 `unmapped.json`，**不被静默丢弃**；
- 30 秒内跑通作为 sanity check。