# 厂商适配器边界

`src/vendor/mod.rs` 定义了 `VendorAdapter` 窄接口：适配器名称、支持的来源类型，以及从脱敏路径读取 `UnifiedFact`。接口只负责输入转换，不包含生产写入、自动下发、凭证管理或临床决策。

## 当前 MVP

- `mock`：离线联调适配器，验证本地路径后返回固定五条 `SampleFacts`，不连接 HIS、数据库或厂商服务。
- `mysql`、`tsql`、`dameng`、`oracle`：仅保留 trait 实现框架，调用会返回“尚未在 MVP 实现；仅支持 mock”，不会加载数据库驱动。

`distill --vendor mock` 可以显式记录离线适配器选择；其它名称会以非零退出码拒绝，避免产生已连接生产系统的误解。

## 未来接入约定

真正接入某厂商前，应在 `src/vendor/<vendor>.rs` 中实现 `VendorAdapter`，并为该适配器提供：

1. 脱敏 fixture 和离线回放测试，覆盖来源坐标、缺字段与权限失败；
2. 独立的配置 / 凭证注入，不把密钥写入代码、fixture 或 `config.toml.default`；
3. 只读、最小权限的连接层与可观测错误，不在适配器中写回生产 HIS；
4. 统一映射到 `UnifiedFact` 后再交给既有 predicate / skeleton / audit 链路。

在完成沙箱验证和人工签核前，不应把任何未来适配器名称用于生产执行。
