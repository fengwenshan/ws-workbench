# VPN 连接时延与「就绪」判定（设计）

日期：2026-11-27
状态：设计（待实施）
范围：Windows 为主，macOS 行为不变

## 背景

### 实测时间账（2026-11-27 21:00，Windows 11 + 内置 openconnect 9.21 + ocserv 0.12.6）

从点击「连接」到系统通知「VPN 已连接」共 **42 秒**，到用户真正能访问内网共 **49 秒**：

| 时刻 | 阶段 | 段耗时 | 归因 |
| --- | --- | --- | --- |
| 21:00:20 | 点连接 | — | |
| 21:00:22 | worker 提权起来 | 2s | `schtasks /Run` + 进程启动 |
| 21:00:27 | 首份网络快照 | **5s** | 3 次 PowerShell 快照 + 1 次清 NRPT + 1 次清残留半默认路由（`powershell.log` #1–#6） |
| 21:00:28 | openconnect 启动 | 1s | `--version` + 生成脚本 + 清服务器主机路由 |
| 21:00:41 | 隧道配置完成 | **13s** | 认证在 :28 就完成（`CSTP connected`）；**12 秒空转在等 DTLS**，见下 |
| 21:00:47 | worker 才处理到脚本回报 | **6s** | 隧道网卡自己的地址上线触发地址变更事件 → `poll_network_change` 先睡 1.2s 再跑**全量快照** |
| 21:00:53 | 开始布线 | **6s** | 同一个事件第二次触发同样的快照 |
| 21:00:56 | IP 规则装好 | 3s | `223.5.5.5/32` 与 `192.168.6.115/32` 各起一次 PowerShell |
| 21:00:58 | NRPT 就绪 | 2s | 列出 + 写入 + 校验各一次 PowerShell |
| 21:01:01 | 诊断 dump | 2s | `Format-Table` 全家桶，卡在 connected 之前 |
| 21:01:02 | **通知「已连接」** | +0.6s | 主进程 600ms 轮询 |
| 21:01:09 | `api.risencn.com` 的 `/32` 注入 | +7s | 用户自己的访问触发了系统解析，再被 3 秒一轮的缓存扫描捞到 |

第二次测量（21:16，加 `-vv`）复现同一形态，DTLS 空转约 20 秒。

### DTLS 是本轮最大的单点

`-vv` 日志里，`CSTP connected` 之后是连续 25 条
`Delaying tunnel with reason: DTLS MTU detection` + `No work to do; sleeping for 1000 ms...`，
累计 12–20 秒，最后 `DTLS handshake timed out` 才 `Configured as 192.168.137.39`。

原因：libopenconnect 在 DTLS 起来**之前**不配置隧道（要用 DTLS 做 MTU 探测），
而本机网络到 `39.170.52.238:1218` 的 UDP 不通（没有 ICMP 回绝，只能等满超时）。
服务端其实已经下发了 `X-CSTP-MTU: 1333` / `X-CSTP-Base-MTU: 1399`，这个探测在这套部署上是纯浪费。

> 日志里那两行 `Please enter your username.` / `Please enter your password.` 是**误导**：
> openconnect 的 stdout 是管道（块缓冲），这两行是认证阶段写下的、在 DTLS 空闲循环里才被刷出来。
> 证据：它们出现在 `CSTP connected` 之后，且之后没有任何新的 `POST /auth`。

二进制里可用的开关只有 `--no-dtls`（无 `--no-dtls-mtu-detection`，也没有相关环境变量）。

**已确认**（2026-11-27 21:26，同一台机器、同一服务端，额外参数加 `--no-dtls`）：
`Configured as 192.168.137.39, with SSL connected and DTLS disabled` 紧跟 `CSTP connected` 出现，
整段等待消失，点击 → `connected` **29 秒**（原来 42 秒），隧道/路由/NRPT 全部正常。
这一轮剩下的 29 秒里，两次隧道自身地址触发的全量快照仍占约 12 秒（正是下面的 R2）。

### 「已连接」通知偏早

`phase=connected` 的判据是「脚本回报完成 + 有隧道地址 + 布线装完」
（`worker.rs` 的 `start_engine` 之后直接 `set_phase(Connected)`），
而域名规则的实际地址要等后台解析线程（`split.rs` 的 `resolve_loop`）。
通知绑在 phase 跃迁上（`commands.rs` 的状态轮询 + `notify.rs::triggers`），
于是出现「通知说连上了，访问内网还要再等」：

- 通知在 21:01:02（布线完成），首个可用内网地址在 21:01:09；
- `docs/platform.md` / `docs/features.md` 已经承认「首个请求可能失败一次、约 3 秒后重试即通」，
  这条限制在用户侧等价于「通知发早了」。

还有一个**竞态**放大了它：`split.rs::apply` 先 `start_resolver()` 起扫描线程，
几行之后才 `flush_dns_cache()`。flush 会清掉「连接前应用已经解析过的名字」，
而 Windows 没有本机转发器，这份系统 DNS 缓存是首批 `/32` 的唯一来源。

### 稳态开销

`powershell.log` 4 分钟 145 次调用；连接稳定后仍是每 ~4.5 秒 2 次
（一轮缓存扫描 + 一轮幂等 `ensure_onlink_routes`），永不停止。

## 目标

1. **点击 → 通知 ≤ 10 秒**（现状 42–49 秒），且通知时刻等于「内网地址可用」时刻。
2. 稳态不再每几秒起 PowerShell。
3. macOS 行为不变；Windows 专用实现不写进共享文件。
4. 每一段有可复现的耗时日志，改完能给出前后对比。

## 方案

### 1. DTLS：不再等它（解决问题 2 的最大一段）

| 方案 | 做法 | 代价 |
| --- | --- | --- |
| D1 | 默认加 `--no-dtls` | 永久失去 DTLS（UDP）通道；在 UDP 可用的网络上是吞吐损失 |
| D2（推荐） | **记住上次 DTLS 结果**：超时过的服务器，后续连接自动加 `--no-dtls`；换网（netwatch 已有事件）或超过 24 小时再试一次 | 首次在陌生网络仍多等 12–20 秒 |
| D3 | 每配置一个「尝试 DTLS」勾选 | 把技术细节暴露给用户，违反界面规范 |

选 D2。落点：会话目录 `dtls.state`（一行：结果 + 时间 + 当时的物理网关），
worker 在拉起 openconnect 前读它，决定是否追加 `--no-dtls`；日志给一行
`[隧道] 上次 DTLS 握手超时（UDP 不通），本次跳过 DTLS 以加快连接`。

**先验证**：临时在「额外参数」里加 `--no-dtls` 连一次，确认时延掉 12–20 秒且隧道/路由正常，
再写代码。

### 2. 隧道自己的地址事件不触发全量快照（省约 12 秒）

`netwatch` 的 Windows 回调只把代号 +1，把「哪块网卡变了」丢了；
worker 只能靠全量快照去比。改：

- 回调里额外记下最近一次变更的 `InterfaceIndex`（`MIB_UNICASTIPADDRESS_ROW` 自带）；
- `poll_network_change`：变更接口 == `status.tun_index` 时只更新代号、**不做快照**；
- 兜底：`phase != connected` 期间、以及距上次快照 < 2 秒时，一律不跑快照。

### 3. 诊断 dump 离开关键路径（省 2 秒）

`dump_network_state` 只是排障用的，挪到 `set_phase(Connected)` **之后**另起线程做，
失败不影响连接。

### 4. 布线批量化（省 4 秒）

- `install_routes`：Windows 侧把所有静态路由 + IP 规则合成**一次** `ensure_onlink_routes`，
  现在是每条 CIDR 一个 PowerShell；
- NRPT：先查一次 → 写入 → 只在「计数为 0 或调用方要求」时再查一遍校验（少一次调用）；
- 快照的 3 次查询合并成 1 次脚本。

### 5. 「就绪」信号，通知跟着它走（解决问题 1）

- `split` 解析线程首轮跑完（缓存扫描 + 主动解析 + 注入）后置一个 `ready` 标志，并写日志
  `[就绪] 首轮解析完成：N 个内网地址已注入`；
- `status.json` 增加 `ready: bool`（默认 false，断开时清掉）；
- `notify::Snapshot` 增加 `ready`，`Trigger::Connected` 的判定从
  「phase 跃迁」改为「phase 跃迁 **且** ready」；**兜底**：connected 后超过 5 秒仍没 ready
  也发（避免降级场景永远不提示）；
- 界面文案不变，`connected_message` 不动。

### 6. 缓存预热（修竞态，让「首批」可预期）

`split.rs::apply` 的顺序改成：装 NRPT → **读一次系统 DNS 缓存** → flush → 用这份快照作为
解析线程的第 0 轮 → 起线线程。这样「连接前用户已经访问过的内网域名」不会再被自己 flush 掉，
`ready` 也有了确定的时间点（一次 PowerShell + 一次解析）。

## 平台拆分（AGENTS.md §7）

这批改动会落到 `vpn/worker.rs` / `vpn/split.rs` / `vpn/route.rs`，三者都在「存量未拆清单」里。
按**最小拆分**执行（只拆这次要动的部分，逻辑搬家不改行为）：

| 现在 | 拆成 |
| --- | --- |
| `worker.rs::take_snapshot` / `dump_network_state` | `vpn/netstate/{mod,common,windows,macos}.rs`（Windows 侧后续换 Win32） |
| `route.rs` | `vpn/route/{mod,common,windows,macos}.rs` |
| `split.rs` 的 Windows 解析/注入/NRPT 段 | `vpn/split/windows.rs`（整段搬迁） |

`split.rs` 剩余部分的下一次拆分在 `docs/development.md` 的未拆清单里继续登记。

## 观测（先做，后改）

`worker.log` 增加分段耗时，T0 = worker 进程启动：

```
[耗时] T+0ms  worker 就绪
[耗时] T+5123ms openconnect 启动
[耗时] T+13104ms CSTP connected
[耗时] T+13310ms 隧道配置完成（脚本）
[耗时] T+14250ms 布线完成
[耗时] T+15100ms 就绪（首批 N 个地址）
```

主进程侧再补一行「点击 → worker 启动」的毫秒数（`started_at` 已有，只需在点击时记一次）。
这条日志是本次改造唯一的验收 KPI。

## 验收

| 场景 | 期望 |
| --- | --- |
| 首次连接（陌生网络，DTLS 未记忆） | 点击 → 通知 ≤ 20s |
| 再次连接（已记忆 DTLS 不通） | 点击 → 通知 ≤ 10s |
| 通知时刻 | 至少一个规则域名的 `/32` 已注入（或确认无可解析域名） |
| 连接后 30 秒 | `powershell.log` 新增调用 ≤ 4 次（现在约 14 次） |
| 换 Wi-Fi | 仍然自动重连，且重连后 DTLS 会被重新尝试一次 |
| macOS | 行为与日志格式不变，`cargo test --lib` 与 `pnpm build` 绿 |

## 风险

- `--no-dtls` 在 UDP 可用的网络上会降吞吐 → 用 D2 记忆 + 换网重试兜住；
- `ready` 若永远不成立会推迟通知 → 5 秒兜底；
- 拆分搬家有回归风险 → 单独一个提交，先只搬家（不改逻辑），跑完 `cargo test --lib` 再改行为。
