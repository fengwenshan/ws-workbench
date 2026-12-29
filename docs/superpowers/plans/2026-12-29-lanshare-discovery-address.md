# LANLink 发现广播指定网卡实施计划

**Goal:** 设置页显示并切换 LANLink 发现使用的本机 IPv4；默认全部网卡（自动），选定后组播收发、announce 与子网扫描都只走该地址。

**Architecture:** 设置新增 `discovery_ip`；发现线程每 3 秒按「选择 + 可用候选」算生效地址并同步组播成员与发送 socket；子网扫描复用同一规则；快照下发选择 / 候选 / 生效地址给设置页下拉。

**Tech Stack:** Rust 2021（Tauri 2）、Vue 3.5 + TypeScript、ant-design-vue。

**设计文档：** `docs/superpowers/specs/2026-12-29-lanshare-discovery-address-design.md`

## 文件结构

| 文件 | 动作 | 职责 |
| --- | --- | --- |
| `src-tauri/src/lanshare/mod.rs` | 修改 | 设置 / 快照字段、生效地址与校验纯函数、`set_discovery_ip`、刷新 `local_addresses` |
| `src-tauri/src/lanshare/discovery.rs` | 修改 | 按生效地址 join / leave 组播、重建发送 socket（指定时不要默认兜底）、announce 地址 |
| `src-tauri/src/lanshare/subnet.rs` | 修改 | 扫描目标按生效地址计算 |
| `src-tauri/src/commands/lanshare.rs` | 修改 | 新命令 `lan_share_set_discovery_ip` |
| `src-tauri/src/lib.rs` | 修改 | 注册命令 |
| `src/api/lanshare.ts` | 修改 | 类型 + 命令封装 |
| `src/components/lanshare/LanShareSettings.vue` | 修改 | 「广播地址」下拉行 |
| `src/dev/browserTauriShim.ts` | 修改 | 预览数据与新命令 stub |
| `docs/features.md` | 修改 | 功能说明 |
| `docs/superpowers/specs/2026-11-13-lan-share-design.md` | 修改 | 去掉「不做多网卡手动选择」，同步发现地址规则 |

### Task 1: Rust 设置、快照与纯逻辑

- [x] `LanShareSettings` / `LanShareSnapshot` 加字段（`#[serde(default)]`），`new_with_fingerprint` 初始化
- [x] `discovery_addresses_from`、`selected_discovery_address`、`effective_discovery_addresses`、`normalize_discovery_ip`
- [x] `snapshot_of` 填 `discovery_ip` / `discovery_addresses` / `active_discovery_addresses`
- [x] `LanShareState::set_discovery_ip`（校验 + 持久化 + 快照）
- [x] 单测：选择 / 回退、校验、设置兼容、快照

### Task 2: 发现线程与子网扫描

- [x] `bind_socket` 只绑定，不再 join
- [x] `sync_multicast_membership`：join 新地址、leave 旧地址；指定网卡时失败不回退默认接口
- [x] `announce_senders(addresses, allow_default)`，指定时去掉默认出口兜底
- [x] 3 秒检查读取设置；选择 / 生效地址变化时同步组播、发送 socket、`Inner::local_addresses`，写日志
- [x] 60 秒兜底重建使用当前生效地址
- [x] `scan_targets` 接收地址列表；扫描每轮按选择 + 候选算目标
- [x] 单测：子网扫描目标随地址变化

### Task 3: 命令与前端

- [x] 注册 `lan_share_set_discovery_ip`
- [x] API 封装 + 类型字段
- [x] 设置页「广播地址」下拉 + 自动模式生效地址展示 + 失败提示
- [x] dev shim 同步

### Task 4: 验证与文档

- [x] `pnpm build`
- [x] `cd src-tauri && cargo test --lib`
- [ ] `scripts\dev-restart.ps1` 重启，手工切换地址并核对日志
- [x] 同步 `docs/features.md` 与旧设计文档
