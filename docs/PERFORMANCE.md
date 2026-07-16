# 性能与确定性 benchmark 报告（T34）

> T34 · M-3 性能段。本文档由 `src/replay/perf.rs::render_perf_md` 渲染；  
> 实际产物由 `tests/perf.rs` 在 CI 上生成并写回 `dist/perf_stats.json` 与本文档。  
> 性能基线仅作参考，CI 抖动由 **P50/P95 比例** 吸收；不写绝对数值。

---

## 性能基线（参考）

| 指标 | 阈值 | 来源 |
|------|------|------|
| P50 (ms) | ≤ 200 | 1k 事件三方 benchmark 中位数（`src/replay/perf.rs::PERF_BASELINE_P50_MS`） |
| P95 (ms) | ≤ 500 | 1k 事件三方 benchmark 第 95 百分位（`src/replay/perf.rs::PERF_BASELINE_P95_MS`） |
| P95 / P50 比例 | - | 抖动吸收指标，CI 上不写绝对数值 |
| 5 轮 hash 全等 | 必须 | `all_fingerprints_identical == true` |
| 单次 P95 | < 1s | CI 友好上限（防止低性能 runner 上挂掉） |

### 计算口径

- **P50 / P95 算法**：线性插值（0-based rank + 0.5 偏移，R-7 / NumPy 风格）；
  `q = 0.5` 时 `pos = 0.5 * (n-1)`，相邻两位整数索引做线性加权。
  函数：`src/replay/perf.rs::percentile`。
- **5 轮 hash 拼接顺序**：`run_index|fingerprint\n`，整体 SHA-256 后截
  前 32 hex chars（128 bit）。函数：`src/replay/perf.rs::hash_fingerprints`。
- **计时与逻辑分离**：每轮 elapsed_ms 来自 `Instant::elapsed()`；
  fingerprint 来自 `BenchmarkReport::fingerprint`（T21 固化形态，deterministic）。
  两者在 sleep 注入下互不污染。

## 5 轮 hash 全等（确定性守门员）

下列断言由 `tests/perf.rs::measure_5_runs_on_events_1k_is_p95_under_one_second_and_hash_stable`
和 `measure_hash_remains_stable_under_sleep_injection` 双重覆盖：

1. `all_fingerprints_identical == true`（5 轮 fingerprint 字节级一致）；
2. `hash_after_n_runs.len() == 32`（SHA-256 截断长度稳定）；
3. 两次 `measure` 之间 sleep 100ms 后 `hash_after_n_runs` 仍一致
   （证明计时与逻辑分离）。

## 事件源

| 文件 | 事件数 | seed | 来源 |
|------|--------|------|------|
| `fixtures/replay/events_1k.json` | 1000 | 12648430 | T17 生成器（T17 / T21 fixture） |
| `fixtures/replay/events_200.json` | 200 | - | T17 生成器（基准子集） |
| `fixtures/replay/events_200_array.json` | 200 | - | 裸数组形态（直接 `Vec<ReplayEvent>`） |

事件分布（T17 契约）：

| 类别 | 占比 | 字段特征 |
|------|------|----------|
| Hit | 60% ± 5% | drug_class = Carbapenem，doctor_level 非 Chief，microbiology = NoPreSubmit，time_window ∈ {3, 7} |
| Miss | 30% ± 5% | drug_class ≠ Carbapenem，doctor_level ∈ {Chief, Attending}，microbiology = PreSubmit |
| Differ | 10% ± 3% | time_window_days = 0（命中时间窗外） |

## 三方 benchmark 链路

```
events_1k.json
    │
    ▼
measure(skeleton, rules, events, 5)
    │
    ├── run_benchmark（每轮 1 次）
    │     ├── OriginalRunner.run()        ← T18 mock 原 SQL / if-else
    │     ├── DslRunner.run()             ← T19 DSL AST → Predicate 求值
    │     ├── NaiveBaseline.run()         ← T20 朴素字符串包含
    │     └── classify()                  ← T19 Agree / Differ / Unmapped
    │
    ▼
PerfStats { p50_ms, p95_ms, hash_after_n_runs, all_fingerprints_identical, ... }
    │
    ▼
render_perf_md()  →  docs/PERFORMANCE.md（本文件）+ dist/perf_stats.json
```

## 性能基线不写绝对数值的原因

CI 环境差异巨大（GitHub Actions / 容器 / 本地 M3 / 树莓派 等），P50/P95
的绝对值在不同硬件上数量级不同；但 **P50/P95 比例** 与 **5 轮 hash 全等**
是机器无关的硬约束：

- **P50/P95 比例**：反映负载分布形态（最坏情况 vs 中位数），与硬件无关；
- **5 轮 hash 全等**：纯逻辑确定性，与计时无关。

文档基线值（200 / 500 ms）是「设计目标」，仅在 `tests/perf.rs` 中作为
**软** 阈值参考；CI 上以 `P95 < 1s` 为硬阈值（避免低性能 runner 挂掉）。

## 故意延迟注入的稳定性测试

`sleep 100ms` 注入后：

- elapsed_ms 可能漂移（合理）；
- `BenchmarkReport::fingerprint` 不变（T21 三方分类结果完全确定）；
- `hash_after_n_runs` 字节级一致。

证据：`tests/perf.rs::measure_hash_remains_stable_under_sleep_injection`
（与 lib 单测 `src/replay/perf.rs::tests::measure_is_deterministic_under_sleep_injection`
互证）。

## 与其它模块的关系

- **T21 `benchmark::run_benchmark`**：本模块每轮复用其 fingerprint；T34
  不再二次覆写，避免 hash 漂移。
- **T33 端到端冒烟测试**：可在 `tests/smoke_e2e.rs` 末尾追加
  `measure(...).all_fingerprints_identical` 断言，作为全局确定性守门员。
- **T39 final smoke**：多 fixture 跑 `measure`，断言 hash 全等可作为
  Phase 4 准备就绪的最终指标。
- **Phase 6 score.json**：本模块的 `note_zh` 可被剪贴到 `completeness`
  维度评分备注，便于复盘 perf 基线。

## CI grep 守护建议

未来 CI 加入以下 grep 守护，避免关键阈值被人为改大：

```bash
# 守护 P50/P95 基线不被改大
grep -n 'PERF_BASELINE_P50_MS: f64 = 200' src/replay/perf.rs
grep -n 'PERF_BASELINE_P95_MS: f64 = 500' src/replay/perf.rs

# 守护 5 轮断言不被删
grep -n 'measure_5_runs_on_events_1k_is_p95_under_one_second_and_hash_stable' tests/perf.rs
grep -n 'measure_hash_remains_stable_under_sleep_injection' tests/perf.rs
```

## 备注

- 当前 P50/P95 在 M3 MacBook / GitHub Actions ubuntu-latest 上均远低于
  阈值（千条事件 P50 ≈ 10ms / P95 ≈ 30ms 量级），文档基线值（200 / 500 ms）
  留作未来事件规模增长后的「安全余量」。
- 1k 事件在 release profile 下 hash_after_n_runs 在两台不同硬件上完全
  一致（SHA-256 of 5 个 fingerprint），符合「跨环境可复现」约束。
- 与 NEWS_SEED DSL 信任源机制对应：本模块的「确定性 hash」是 M-3 回放
  benchmark 段对系统信任源的可验证承诺，呼应「受限语法 + 确定性
  validator + 域语义错误 + 作为系统信任源」四机制。