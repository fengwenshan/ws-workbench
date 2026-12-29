# LANLink 发现按真实网段扫描与广播地址高亮实施计划

- [x] `mod.rs`：新增 `DiscoveryNetwork` 与 `local_discovery_networks()`，从 netinfo 带出 IPv4 前缀，过滤链路本地
- [x] `subnet.rs`：`scan_targets` 按真实前缀展开，前缀下限 `/22`，排除网络 / 广播 / 自身，多网段去重
- [x] `subnet.rs`：扫描线程按选择后的生效地址筛选网段，范围变化时记日志
- [x] 单测：`/22` 包含 VPN 对端、`/16` 截断、指定地址只扫对应网段、`/24` 行为不变
- [x] 真实网络冒烟：`real_lan_scan` 支持 `LANSHARE_SCAN_IP`，在 VPN 上验证能找到 `192.168.139.212`
- [x] 设置页：`本机地址` 的生效地址高亮，`广播地址` 行右侧地址标签同步
- [x] 同步 `docs/features.md`、原发现地址设计文档与设计里的 `/24` 描述
- [x] `pnpm build` 与 `cd src-tauri && cargo test --lib` 绿
- [ ] 重启应用手工验证设置页高亮与 VPN 内发现（`openconnect` 在跑时等断开后再验）
- [x] 提交修复并发布下一个 beta
