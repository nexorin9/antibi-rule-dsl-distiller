# CLI 与产物契约

> 本文档定义 `antibi-rule-dsl-distiller` 的 **6 条子命令契约**、**统一退出码**、**JSON Schema 形态**、**错误码域对照**。
> 配套阅读：`docs/ERROR_CODES.md`（DSL 错误码参考手册）、`docs/MODULES.md`（模块与 task 映射）。

## 1. 通用约定

### 1.1 退出码（统一 0..5）

| 退出码 | 含义 | 触发场景 |
|--------|------|----------|
| 0 | OK | 全部步骤成功 |
| 1 | 输入错误 | 文件缺失 / 后缀不支持 / 参数解析失败 |
| 2 | 校验失败 | DSL 校验未通过 / evidence 缺失 / 时间窗超界 |
| 3 | 解析失败 | tree-sitter / peg / calamine 等上游 parser 失败 |
| 4 | I/O 错误 | 文件读取 / 写入失败 / xlsx 损坏 |
| 5 | 内部错误 | 不可恢复的 panic / 不可达分支 |

任意阶段错误**立即**返回对应退出码，不静默吞掉。

### 1.2 stdout / stderr 形态

| 流 | 内容 |
|----|------|
| stdout | 关键路径 + 退出码 + 一句话结果（中文） |
| stderr | 中文错误 + 行号 / 单元格 + 错误码（DSL-E001..E006 等） |

`--json` 强制 stdout 仅 JSON（不混 Markdown）；`--quiet` 仅返回退出码。

输出超过 1 KiB 时全部转 `--out-dir/<file>`，stdout 短小。

### 1.3 通用 CLI 参数

| 参数 | 作用 |
|------|------|
| `--config <path>` | 读取 `config.toml`；缺省回落 `config.toml.default` |
| `--out-dir <path>` | 输出目录；默认 `./dist/` |
| `--log-dir <path>` | 日志目录；默认 `./logs/` |
| `--strict` | 启用严格模式（额外校验 evidence 引用完整性） |
| `--quiet` | 仅打印退出码 |
| `--json` | 强制 stdout 仅 JSON |
| `--operator <name>` | manifest operator 字段注入；缺省回落 `[meta] default_operator` |
| `--version` | 打印 PKG_NAME / PKG_VERSION / PKG_DESCRIPTION |
| `--help` | 中文 Usage / Options / 子命令列表 |

## 2. 子命令契约

### 2.1 distill（反向蒸馏）

```
distill <INPUT_DIR> --out-dir <OUT_DIR>
  --vendor <mock>           # 仅接受 mock（MVP 阶段）；其他报 "not implemented in MVP"
  --explain                 # 除 DSL 外输出同名 .natural.md
  --evidence                # 输出 .evidence.md 四维矩阵
  --strict                  # strict 模式下额外校验 evidence
```

输入：脱敏 SQL / Python / JavaScript / xlsx 文件所在目录。

输出（落盘到 `--out-dir`）：

| 文件 | 说明 |
|------|------|
| `skeletons.json` | 规则骨架集合 + 7 类谓词分布 |
| `unmapped.json` | 未归类节点 + reason_enum 体系（不静默丢弃） |
| `rules/<rule_id>.dsl` | 受限 DSL 资产（≤20 关键字） |
| `rules/<rule_id>.natural.md` | 一句话规则说明（`--explain`） |
| `rules/<rule_id>.evidence.md` | evidence 四维矩阵（`--evidence`） |

退出码：0 ok / 1 输入错误 / 3 解析失败 / 4 I/O 错误 / 5 内部错误。

### 2.2 validate（DSL 校验）

```
validate <DSL_FILE_OR_DIR> --report-path <REPORT_JSON>
  --strict
```

输入：单条 `.dsl` 文件或包含多条 `.dsl` 的目录。

输出：JSON 报告，结构：

```json
{
  "files_total": 5,
  "files_passed": 3,
  "files_failed": 2,
  "errors": [
    {
      "file": "rules/rule_03.dsl",
      "line": 3,
      "col": 12,
      "field": "drug_class",
      "error_code": "DSL-E002",
      "msg_zh": "drug_class 字段值 X 不在白名单"
    }
  ]
}
```

退出码：0 全通过 / 2 校验失败（≥1 文件失败） / 3 解析失败。

### 2.3 replay（回放 + benchmark）

```
replay --bench <EVENTS_JSON> --report-dir <REPORT_DIR>
  --seed <u64>              # 默认确定性 seed（与 T17 一致）
  --runs <usize>            # 跑几轮，默认 1；T34 要求 ≥5
```

输入：合成事件流 JSON（`fixtures/replay/events_1k.json`）。

输出：

| 文件 | 说明 |
|------|------|
| `report.json` | BenchmarkReport JSON |
| `report.md` | 中文 Markdown 报告（详见 `docs/benchmark_template.md`） |

BenchmarkReport 字段：

```json
{
  "total_events": 1000,
  "agree_count": 580,
  "differ_count": 120,
  "unmapped_count": 300,
  "naive_baseline_hit_count": 612,
  "naive_baseline_miss_count": 388,
  "naive_baseline_hit_ratio": 0.612,
  "naive_baseline_agree_with_original": 480,
  "naive_baseline_agree_ratio": 0.48,
  "coverage_pct": 0.829,
  "performance_ms_avg": 0.18,
  "sample_diff_ids": ["evt_0042", "evt_0117", "evt_0233"],
  "fingerprint": "antibi-bench-v0.1.0-<sha256>"
}
```

退出码：0 ok / 1 输入错误 / 4 I/O 错误。

### 2.4 diff（行级 diff）

```
diff <DSL_FILE> --out-dir <DIFF_DIR>
  --anchor-sql <SQL_FILE>
  --anchor-config <PY_FILE>
  --anchor-excel <XLSX_FILE>
```

输入：DSL 文件 + 至少 1 个 anchor 文件（SQL / Config / Excel）。

输出：unified diff 格式（--- / +++ / @@），含 `source_anchor` 备注。

退出码：0 ok / 1 输入错误 / 3 解析失败。

### 2.5 sign-off（双签核草稿）

```
sign-off <DSL_FILE> --out-dir <OUT_DIR>
  --operator <name>
```

输入：DSL 文件（manifest 已存在的）。

输出：

| 文件 | 说明 |
|------|------|
| `sign_off_<rule_id>.md` | 双签核草稿 Markdown（信息科 + 临床药师） |
| `sign_off_<rule_id>.pdf` | 离线 PDF（含 SM3 指纹 + source_anchors，不含 PHI） |

退出码：0 ok / 1 输入错误 / 4 I/O 错误。

### 2.6 verify（ZIP 完整性校验）

```
verify <ZIP_FILE>
```

输入：`antibi-rule-<date>.zip`。

输出：

- 成功：stdout 中文一行 + 退出码 0。
- 失败：stderr 中文错误（`字节级 SM3 不匹配` / `ManifestSm3Mismatch` / `FileMissing` / `Sha256Mismatch`）。

退出码：0 ok / 1 输入错误 / 2 校验失败 / 4 I/O 错误。

## 3. JSON Schema 参考

### 3.1 SkeletonReport

```json
{
  "skeletons": [
    {
      "skeleton_id": "skel-sql-0042-03",
      "source_kind": "sql",
      "predicates": [
        {
          "kind": "InClass",
          "drug_class": "CARBAPENEM",
          "evidence": {
            "source_kind": "sql",
            "file_path": "fixtures/sample.sql",
            "line": 42,
            "col": 8,
            "raw_text": "WHERE drug_class = 'CARBAPENEM'"
          }
        }
      ],
      "source_anchors": ["..."]
    }
  ],
  "unmapped_notes": [
    {
      "source_anchor": {...},
      "reason": "DYNAMIC_SQL",
      "hint_zh": "检测到 EXEC(@sql) 动态 SQL，无法静态抽取谓词；请人工复核"
    }
  ],
  "summary": {
    "total_skeletons": 12,
    "total_predicates": 38,
    "total_unmapped": 5,
    "fingerprint": "..."
  }
}
```

完整 schema 在 `schemas/skeleton_report.schema.json`（T38 落地）。

### 3.2 DslErrorReport

```json
{
  "file": "rules/rule_03.dsl",
  "errors": [
    {
      "error_code": "DSL-E002",
      "kind": "UnknownEnumValue",
      "line": 3,
      "col": 12,
      "field": "drug_class",
      "msg_zh": "drug_class 字段值 X 不在白名单"
    }
  ]
}
```

### 3.3 Manifest

```json
{
  "version": "0.1.0",
  "created_at": "2026-07-16T10:30:00Z",
  "operator": "info_sec_engineer",
  "entries": [
    {
      "rule_id": "rule_01",
      "dsl_path": "rules/rule_01.dsl",
      "dsl_sm3": "...",
      "dsl_sha256": "...",
      "source_anchors": [...]
    }
  ],
  "summary": {
    "total_entries": 5,
    "fingerprint": "..."
  }
}
```

完整 schema 在 `schemas/manifest.schema.json`。

### 3.4 BenchmarkReport

见 §2.3。

## 4. 错误码域对照

DSL 错误码 6 类（详见 `docs/ERROR_CODES.md`）：

| 错误码 | 含义 | 触发 |
|--------|------|------|
| DSL-E001 | ParseFailure | peg 解析失败 |
| DSL-E002 | UnknownEnumValue | drug_class / doctor_level / precondition 不在白名单 |
| DSL-E003 | TimeOutOfRange | within_days 超出 1..=365 |
| DSL-E004 | MissingEvidence | evidence 缺 guideline_id / payer_doc |
| DSL-E005 | EmptyEvidenceValue | evidence 字段值为空 |
| DSL-E006 | AmbiguousPredicate | 同一字符串匹配多个 predicate_kind |

CLI / 解析 / I/O 错误码另见 `src/cli/exit.rs` 的 `ExitCode` 枚举。

## 5. 与 `docs/INSTALL.md` / `docs/MODULES.md` 的衔接

- 安装 / 构建 / 自检命令见 `INSTALL.md`。
- 模块 → task.json id 映射见 `MODULES.md`。
- DSL 错误码详细说明见 `ERROR_CODES.md`。
- 反迁移机制与 NEWS_SEED 4 命题对照见 `NEWS_SEED_TRACEABILITY.md`。