# 安装与运行指南

> 本文档说明在**离线、本机脱敏**环境下如何构建与自检 `antibi-rule-dsl-distiller`。
> **不**包含生产接入、HIS / LIS / EMR 直连、医保 / 卫健委接口调用步骤。
> 涉及临床药师 / 信息科 / 医保办的人工签核流程见 `docs/CONTRACT.md` 与 `docs/ERROR_CODES.md`。

## 1. 环境准备

### 1.1 操作系统与工具链

| 项目 | 最低版本 | 推荐版本 | 备注 |
|------|----------|----------|------|
| Rust toolchain | stable 1.74 | stable 1.96+ | 通过 `rustup` 安装 |
| CMake（C 依赖） | 3.10+ | 系统默认 | tree-sitter 在某些平台需要 |
| 操作系统 | macOS 12+ / Ubuntu 22.04+ / Windows 11 (WSL2) | — | 不支持 32 位 |

### 1.2 安装 Rust

```sh
# 推荐使用 rustup；离线环境请提前下载离线安装包
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
rustup default stable
rustc --version   # 期望 rustc 1.96.0 (stable) 或更新
cargo --version   # 期望 cargo 1.96.0 或更新
```

### 1.3 离线 / 镜像源（可选）

若环境无法访问 crates.io，可配置国内镜像：

```sh
# 写入 ~/.cargo/config.toml
mkdir -p ~/.cargo
cat > ~/.cargo/config.toml <<'EOF'
[source.crates-io]
replace-with = "tuna"

[source.tuna]
registry = "sparse+https://mirrors.tuna.tsinghua.edu.cn/crates.io-index/"
EOF
```

## 2. 构建

### 2.1 Release 构建

```sh
cd antibi-rule-dsl-distiller
cargo build --release
```

期望产物：`target/release/antibi-rule-dsl-distiller`（约 8–12 MB）。

### 2.2 启用 JSON Schema 校验（可选）

T38 的 JSON Schema 自检通过 feature flag 启用：

```sh
cargo build --release --features full
```

不启用 `--features full` 时所有功能（distill / validate / replay / diff / sign-off / verify）正常工作，仅 manifest 等产物的运行时 schema 自检跳过。

### 2.3 构建验证

```sh
./target/release/antibi-rule-dsl-distiller --version
```

期望输出：

```
antibi-rule-dsl-distiller 0.1.0
将现网 HIS / 合理用药系统中的硬编码抗菌药物规则反向蒸馏为受限、可审计、可版本化的 DSL 资产
```

`--help` 期望输出 6 条子命令（distill / validate / replay / diff / sign-off / verify），column 中文。

## 3. 自检（一行命令跑通 demo）

### 3.1 准备脱敏 fixture

`fixtures/` 已包含：

- `fixtures/sample.sql` — 脱敏 SQL 存储过程片段（5 类规则 + 1 条带 unmapped 动态 SQL）
- `fixtures/sample.py` — 脱敏 Python if-else 配置（含药物分类判定）
- `fixtures/sample.xlsx` — 脱敏二级医院 Excel 5 列表（含合并单元格 / 公式 / 日期）
- `fixtures/replay/events_1k.json` — 1,000 条合成回放事件

**所有 fixture 不含真实批号 / 住院号 / 患者姓名 / 身份证号**。

### 3.2 一行命令跑通全链路

```sh
./scripts/run_sample.sh
```

期望在 30 秒内产出 ≥ 4 类产物：

```
dist/rules/<rule_id>.dsl          # 受限 DSL 资产
dist/rules/<rule_id>.natural.md   # 中文自然语言描述
dist/skeletons.json               # 反迁移得到的规则骨架
dist/unmapped.json                # 未归类节点（不静默丢弃）
dist/diffs/<rule_id>.diff         # 原 SQL/Config/Excel → DSL 行级 diff
dist/report.json                  # benchmark 三档计数 + 性能均值
dist/report.md                    # benchmark 中文 Markdown 报告
dist/antibi-rule-<date>.zip       # 飞检审计包（含 manifest + SM3 + 双签核草稿）
```

末尾打印「30 秒内跑通」标语 + 产物清单。

### 3.3 仅跑某条子命令

```sh
# 仅反向蒸馏
./target/release/antibi-rule-dsl-distiller distill fixtures/ --out-dir dist/

# 仅校验 DSL
./target/release/antibi-rule-dsl-distiller validate dist/rules/*.dsl --report-path dist/validate_report.json

# 仅跑 benchmark
./target/release/antibi-rule-dsl-distiller replay --bench fixtures/replay/events_1k.json --report-dir dist/

# 仅生成 diff
./target/release/antibi-rule-dsl-distiller diff dist/rules/<rule_id>.dsl --out-dir dist/diffs/

# 仅生成双签核草稿
./target/release/antibi-rule-dsl-distiller sign-off dist/rules/<rule_id>.dsl --out-dir dist/sign_off/

# 仅校验 ZIP
./target/release/antibi-rule-dsl-distiller verify dist/antibi-rule-<date>.zip
```

## 4. 测试

### 4.1 单元 + 集成测试

```sh
cargo test --all
```

期望：所有测试绿，含 SQL loader / Config loader / Excel loader / DSL grammar / type check / time check / evidence check / ReplayEvent / DSL runner / original runner / classify / baseline / benchmark / SM3 manifest / diff / sign-off / zip / verify / cli_e2e 等 30+ 测试文件。

### 4.2 clippy + build 检查

```sh
cargo clippy --all -- -D warnings
cargo build --release
```

### 4.3 文档自检

```sh
cargo test --test docs_check
```

期望：每篇 docs 文件首行是 H1、含中文标题、不含 emoji 装饰。

## 5. 故障排查

### 5.1 tree-sitter 编译失败

症状：`error: failed to run custom build command for tree_sitter_sql`

解决：

```sh
# macOS
xcode-select --install

# Ubuntu
sudo apt-get install build-essential clang libclang-dev

# Windows (WSL2)
sudo apt-get update && sudo apt-get install build-essential
```

### 5.2 calamine 读取 xlsx 失败

症状：脱敏 fixture 读取时返回 `I/O error` 而非 panic。

解决：确认 `.xlsx` 文件未被其他程序占用；本工具对损坏 xlsx 返回错误而非 panic，符合 MVP 约束。

### 5.3 SM3 引擎初始化失败

症状：`sm3 not available` 报错。

解决：本工具通过 `sm3` crate 启用 SM3，无需依赖 OpenSSL。若平台不支持 SM3 编译，回落 SHA-256（manifest 仍含两种指纹）。

### 5.4 fixture 缺失

症状：`fixtures/sample.sql not found`。

解决：所有 fixture 已纳入仓库根目录；若 `git clone` 后缺失，请确认 `.gitattributes` 未把 `fixtures/*.xlsx` 误标 LFS，本仓库的 xlsx 直接入库。

## 6. 升级与回退

### 6.1 升级 Rust 工具链

```sh
rustup update stable
cargo clean
cargo build --release
```

### 6.2 回退到上一版本

```sh
git checkout v0.1.0   # 或指定 commit hash
cargo build --release
```

回退**不**影响 `dist/` 下的产物（产物与构建版本解耦），但 verify 子命令对 ZIP 重算 SM3 时需保证 manifest 中的版本字段与当前 binary 版本一致，否则报 `ManifestSm3Mismatch`。

## 7. 边界声明（再次强调）

- 本工具**仅**在**本机脱敏 fixture** 上运行；**不**连生产 HIS / LIS / EMR / 医保；
- **不**输出诊断 / 治疗建议；
- **不**自动下发或写入任何生产系统；
- **不**替代临床药师 / 信息科 / 医保办的人工签核；
- **不**触碰真实患者数据；合成事件由 `replay/event_gen.rs` 用 `rand 0.8 + 固定 seed` 生成。