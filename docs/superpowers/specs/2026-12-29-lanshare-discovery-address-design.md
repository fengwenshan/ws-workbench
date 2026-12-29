# LANLink 发现广播指定网卡设计

- 日期：2026-12-29
- 基线：`beta` 分支
- 目标：设置页能看到当前用于发现（组播广播 + 子网扫描）的地址，多 IP 时能切换；默认保持「全部网卡（自动）」。

## 1. 背景

多网卡 / 开 VPN 的机器上，设置页「本机地址」只把全部 IPv4 并列显示（如 `192.168.136.98 · 192.168.3.2`），看不出发现报文从哪块网卡发出去，也没法只让 LANLink 在局域网网卡上发现。

当前实现（`discovery.rs` / `subnet.rs`）：

- 组播发送按本机每个非链路本地 IPv4 各建一个 socket（`IP_MULTICAST_IF` 钉网卡），另外始终保留一个走系统默认路由的兜底 socket；
- 接收 socket 在启动时加入所有网卡的组播组，网络变化时只补 join；
- announce 的 `addresses` 带本机全部 IPv4；
- 子网扫描扫全部 IPv4 所在的 `/24`。

后果：用户无法判断某个时刻到底哪块网卡在发广播，也无法排除 VPN / 虚拟网卡。旧设计把「多网卡手动选择」列为非目标，本次补上，默认行为不变。

## 2. 设计

### 2.1 设置与快照

`LanShareSettings` 新增 `discovery_ip: Option<String>`（`lan_share.json`，沿用该文件明文 JSON 的约定）：

- `None` = 全部网卡（自动），与现在一致；
- `Some(ip)` = 只用这一个本机 IPv4 做发现。

`LanShareSnapshot` 新增三个字段供设置页展示：

| 字段 | 含义 |
| --- | --- |
| `discovery_ip` | 保存的选择；`null` 表示自动 |
| `discovery_addresses` | 当前可选的发现地址（本机非链路本地 IPv4） |
| `active_discovery_addresses` | 当前实际生效的地址；选定地址不在本机时回退为全部候选 |

候选地址 = `local_ipv4_addresses()` 去掉 `169.254.0.0/16`，与现有组播过滤规则一致。快照从 `Inner::local_addresses` 推导，不额外触发网卡枚举；发现线程在地址变化时同步刷新 `Inner::local_addresses`。

### 2.2 生效规则

- 选定地址仍在本机候选里 → 只使用该地址；否则视为自动（全部网卡），并在发现日志里记一次 warn。设置保留，地址回来（例如重新连上该网络）后自动恢复生效，不悄悄改写用户的选择。
- 生效后，`announce.addresses` 只带生效地址（自动时仍是全部候选，与现在一致）。

### 2.3 发现线程

发现线程每 3 秒的换网检查里同时读取 `discovery_ip`：

- 生效地址集合变化或选择变化时：
  - 组播成员关系按新集合同步：新地址 join，移出的地址 leave（旧实现只 join 不 leave，切换网卡后会继续收到被排除网卡的组播）；
  - 重建发送 socket，只按生效地址绑定并设置 `IP_MULTICAST_IF`；**指定网卡时不再保留默认路由兜底 socket**，避免广播又走回 VPN / 默认出口；
  - 更新 `Inner::local_addresses` 以刷新设置页候选；
  - 本机地址真的变化时照旧刷新设备身份。
- 60 秒定期重建发送 socket 时使用当前生效地址与是否指定网卡的标记，不再重新枚举全部地址。
- `169.254.x` 仍然不参与；指定地址不可用时自动回退为全部候选（含默认出口兜底）。
- 停止 / 启动行为不变；HTTP 服务仍监听 `0.0.0.0:53417`，只是发现流量按所选网卡走。

### 2.4 子网扫描

`subnet::scan_targets` 改为接收本机地址与网卡前缀；每轮扫描前用与发现线程相同的「选择 → 生效地址」规则取地址。扫描按网卡真实前缀展开（VPN 常见 `/22`），前缀小于 `/22` 时只扫该地址所在的那块 `/22`；指定网卡时只扫该地址所在网段。详见 [按真实网段扫描设计](2026-12-29-lanshare-discovery-prefix-design.md)。

### 2.5 命令与前端

- 新命令 `lan_share_set_discovery_ip(ip: Option<String>)`：空串 / `null` 回退自动；非空必须是本机当前可用的发现地址（合法 IPv4、非链路本地），否则返回可展示的错误。保存后推快照，发现线程 3 秒内切换。
- `src/api/lanshare.ts` 增加类型字段与 `setLanShareDiscoveryIp(ip: string | null)`。
- 设置页在「本机地址」下新增「广播地址」行：antd `Select`，选项为「全部网卡（自动）」+ 每个候选地址；自动模式下在右侧用等宽字体列出实际生效的地址。选定地址已不在本机时，该选项标「当前不可用」，并显示回退后的生效地址。「本机地址」与右侧生效地址都渲染为地址标签，当前参与广播的用绿色底 + 绿色加粗文字 + 绿点高亮，未参与的弱化显示（见后续的按真实网段扫描设计）。
- 切换后给出成功 / 失败提示；失败原因写进界面提示。日志记录「发现地址设置变更」与每次 join / leave 结果。

## 3. 影响面与风险

- 改动文件：`src-tauri/src/lanshare/{mod.rs,discovery.rs,subnet.rs}`、`src-tauri/src/commands/lanshare.rs`、`src-tauri/src/lib.rs`、`src/api/lanshare.ts`、`src/components/lanshare/LanShareSettings.vue`、`src/dev/browserTauriShim.ts`、`docs/features.md`、旧设计文档 `2026-11-13-lan-share-design.md`。
- 默认 `None` 时行为与原来一致（包括默认出口兜底 socket；子网扫描在后续修订中改为按真实前缀，见 2.4）。
- 指定某个地址后，其他网络上的设备不再收到我们的 announce；切回自动或该地址恢复后重新可见。已经在线的对端 15 秒后按心跳超时离线。
- 文件传输不受所选地址限制：HTTP 服务仍监听所有网卡的固定端口，对端按 announce 里的地址回连；本机向已知设备的发送也照旧按探测结果选地址。

## 4. 验收

- 单测：生效地址选择 / 回退、命令参数校验（非法 / 链路本地 / 不在本机）、设置反序列化默认值、快照字段、子网扫描只覆盖选中地址所在网段。
- `pnpm build` 与 `cd src-tauri && cargo test --lib` 绿。
- 重启应用后：设置页能看到「广播地址」；自动模式下显示全部候选；切换到某个 IP 后日志出现「发现地址设置变更」、发送 socket 只剩该地址且无默认出口兜底；切回自动恢复。

## 5. 后续变更（2026-12-29 当日）

手动指定发现地址的能力已按用户要求撤销：不再持久化 `discovery_ip`、不再提供 `lan_share_set_discovery_ip` 命令与设置页下拉，始终使用全部可用网卡（自动）；仅保留快照里的 `active_discovery_addresses` 供设置页用绿色标出参与广播的 IP，以及按网卡真实前缀扫描 VPN `/22` 的修复。
