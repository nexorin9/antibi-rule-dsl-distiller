# Benchmark 报告模板

> 本模板由 T21 固化：`src/replay/benchmark.rs::render_markdown` 输出形态。  
> CLI `replay --bench` 子命令（计划由 T26 接驳）落 `report.json` + 本文件。  
> 所有 column 名保持中文；JSON 字段允许英文以便结构化解析。

## 用途

1. **三档分类**（agree / differ / unmapped）汇总原实现、DSL 实现与朴素 baseline 在同一组合成事件上的求值结果。
2. **覆盖率（coverage_pct）**衡量 DSL 与原实现的语义保持度；`coverage_pct = agree / (total - unmapped)`，**故意排除 unmapped**（语义不能等价）。
3. **朴素 baseline 对照**作为「真实语义比对的天花板对照点」：若 baseline 一致率 ≥ DSL 一致率，说明 baseline 是 trivial 字符串匹配，丧失对照意义。

## Markdown 模板结构

```
# Benchmark 报告

总事件数: <N>

## 三档分类

| 分类 | 计数 | 占比 |
|------|------|------|
| agree | <a> | <a/N> |
| differ | <d> | <d/N> |
| unmapped | <u> | <u/N> |

## DSL/原实现 一致率 (coverage_pct)

<coverage_pct>

## 朴素 baseline 对照

| 指标 | 数值 |
|------|------|
| baseline hit | <bh> |
| baseline miss | <bm> |
| baseline 命中率 | <bhr> |
| baseline 与原实现一致数 | <bag> |
| baseline 与原实现一致率 | <bagr> |

## 性能均值 (ms)

<perf_ms_avg>

## 备注

<note_zh>

fingerprint: `<fp>`
```

## 字段对照（Markdown ↔ JSON）

| Markdown 表头（中文） | JSON 字段（英文） | 含义 |
|---|---|---|
| 总事件数 | `total_events` | 事件总数 |
| 分类 / 计数 / 占比 | `agree_count` / `differ_count` / `unmapped_count` | 三档分类及占比 |
| DSL/原实现 一致率 | `coverage_pct` | agree / (total - unmapped) |
| baseline hit | `naive_baseline_hit_count` | 朴素 baseline 命中数 |
| baseline miss | `naive_baseline_miss_count` | 朴素 baseline 未命中数 |
| baseline 命中率 | `naive_baseline_hit_ratio` | hit / total |
| baseline 与原实现一致数 | `naive_baseline_agree_with_original` | 朴素与原实现命中位一致的事件数 |
| baseline 与原实现一致率 | `naive_baseline_agree_ratio` | bag / total |
| 性能均值 | `performance_ms_avg` | 单事件平均求值耗时（ms） |
| 备注 | `note_zh` | 中文备注 |
| fingerprint | `fingerprint` | 确定性 fingerprint 字符串 |

## 不变约束

1. **三档合计 == total_events**：在所有有效场景下 `agree_count + differ_count + unmapped_count == total_events`。
2. **coverage_pct ∈ [0, 1]**：覆盖率必须落在合法区间。
3. **baseline_agree_ratio ≤ coverage_pct + ε**（ε ≈ 0.05，sanity check 容差）：朴素 baseline 一致率不得**显著**高于 DSL 一致率。
4. **performance_ms_avg ≥ 0** 且必须有限（NaN / Infinity 视为失败）。
5. **fingerprint 确定性**：相同输入下两次跑产出一致 fingerprint，便于跨进程回归。
6. **Markdown 报告禁止英文 column 名**：column 标题必须中文（"分类" / "计数" / "占比" / "指标" / "数值"），结构化字段在 JSON 中允许英文。

## 与 T20 sanity check 的关系

T20 第 5 步要求朴素 baseline 应当 ≤ DSL 与原实现一致率；本模板的「朴素 baseline 对照」段是这条 sanity check 的**渲染出口**，CLI 落 Markdown 报告后由人工 / 飞检材料复核。

## 与 T34 性能 P50/P95 的衔接

当前模板的 `performance_ms_avg` 是平均值；T34 在 `events_1k.json` 上额外记录 P50 / P95 / 5 轮 hash 比对，固化到 `docs/PERFORMANCE.md`。本模板字段保持稳定，P50/P95 不直接渲染到此报告，避免 column 名膨胀。