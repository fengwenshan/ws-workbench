# VPN 首连接的 DTLS 空转（macOS）——设计

日期：2026-11-29
状态：已实施（2026-11-30，beta.18）
范围：连接过程，两个平台共用；不改 Windows 专用实现

## 背景

Windows 侧的连接时延优化（[2026-11-27 设计](2026-11-27-vpn-connect-latency-and-readiness-design.md)）已经把 PowerShell 批量、快照合并、稳态轮询、就绪信号这几项做完。macOS 上这些开销本来就不存在（没有 PowerShell，`netstat`/`ifconfig` 毫秒级），逐项核对后不需要照搬。

剩下唯一有量级的一段是 **DTLS 等待**，macOS 同样中招。

### 实测（2026-11-29 11:19，macOS 26.6.2 arm64，内置 openconnect v9.21，ocserv，`vpn.risencn.com:1218`）

`worker.log` 的时间账：

| 时刻 | 阶段 | 段耗时 |
| --- | --- | --- |
| T+0ms | worker 就绪 | — |
| T+116ms | 网络快照完成（ifconfig + netstat + route） | 116ms |
| T+290ms | openconnect 启动 | 174ms |
| T+701ms | CSTP 已连接（认证完成） | 411ms |
| **T+13,991ms** | 隧道配置完成（脚本） | **13,290ms** |
| T+14,235ms | 布线完成 / 就绪 / 通知 | 244ms |

同一份日志里的关键两行：

```
DTLS handshake failed: Resource temporarily unavailable, try again.
Configured as 192.168.136.98, with SSL connected and DTLS in progress
[隧道] DTLS 不可用（配置隧道前等 13282 毫秒），本次隧道改走 HTTPS；已记下，下次连接跳过这段等待
```

**14.2 秒里有 13.3 秒（93%）是 DTLS 空转**：libopenconnect 在 DTLS 起来之前不做隧道配置（要拿 DTLS 做 MTU 探测），而到 `39.170.52.238:1218` 的 UDP 不通、也没有 ICMP 回绝，只能等满超时。

值得注意的是：**失败信号在 `T+701ms` 就到了**（`DTLS handshake failed`），只是此时 openconnect 已经在跑、参数改不了。重连本身很便宜——那时隧道还没配置、vpnc 脚本没跑、一条路由都没装、通知也没发。

### 现有缓解与它的缺口

`dtls.state` 记忆已经生效：这趟判定「DTLS 不可用」后写进会话目录，下次连接在
`connect_openconnect` 里读到就追加 `--no-dtls`，`dtls_skipped = true`。所以**第二趟连接是 1.4 秒级**。

缺口有三种场景，每种都要再等满 13 秒：

- 全新机器第一次连接；
- 已连接时点「检查网络」发现出口变化（`clear_dtls_state`，因为新网络可能放行 UDP）；
- 距上次记录超过 24 小时（`DTLS_STATE_TTL`）。

（断开状态下换网时按钮不存在、没有清理机会，记录会留到 TTL；那趟沿用跳过 DTLS 的路径，不会多等 13 秒，代价是继续走 HTTPS。）

## 目标

1. 首连接（含上面三种场景）的 DTLS 空转从 13.3 秒降到 ≤ 3 秒，总耗时 ≤ 5 秒。
2. 不误伤 UDP 可用的网络：那边一次都不重连，行为与现在一致。
3. 不加新的平台分支；Windows 走同一套逻辑（那边同样是 12–20 秒空转）。
4. 不改界面、不加设置项。

## 方案：早失败 + 2 秒耐心，重连一次

不自己发 DTLS ClientHello 去探测：报文构造稍有偏差服务端就静默，等于「永远误判 UDP 不通」，而且 CI 里没法验证，只有实机能测。改为**复用 openconnect 自己给出的失败信号**，在隧道还没配置的窗口里，带 `--no-dtls` 重连一次。

### 触发判据（纯逻辑，可单测）

```rust
fn should_retry_without_dtls(
    seen_dtls_failure: bool,   // 本趟见过 openconnect 的 DTLS 失败行
    already_skipped: bool,     // 本趟已经带 --no-dtls
    tunnel_configured: bool,   // 已经走到「布线完成」
    since_cstp: Option<Duration>,
) -> bool
// seen_dtls_failure && !already_skipped && !tunnel_configured && since_cstp >= 2s
```

- 失败行认两种文案：`DTLS handshake failed: …`（实测 macOS 上是 `Resource temporarily unavailable`）与 `DTLS handshake timed out`（Windows 上见过）。同一件事、不同网络报得不一样，现有代码只认了后者。
- 2 秒耐心窗口：单次丢包重传能恢复的网络不重连；实测这条网络上 2 秒时隧道必然还没配置，所以该省的一定省得到。
- `since_cstp` 取 `cstp_at`（`CSTP connected` 那一行记下的时刻），已经存在。

### 数据流

1. `handle_line` 看到 DTLS 失败行 → 只置 `dtls_failed_seen = true`，不当场动作（要留耐心窗口）。
2. worker 主循环（200ms 节拍）每次用上面的判据评估一次。
3. 判据成立时：
   - `mark_dtls_slow("首次 DTLS 握手失败")` → 写 `dtls.state`；
   - 杀掉 openconnect、`cleanup_routes()`、阶段回到「连接中」；
   - 返回 `TunnelRun::Restart`，由外层循环重新拉起一趟（与换网重连同一个返回分支，但那条路径已经没有生产者——netwatch 已删除，本单是它的第一个使用者；重试路径不清 DTLS 记录）。
4. 第二趟 `connect_openconnect` 读到 `dtls_blocked()` → 追加 `--no-dtls`、`dtls_skipped = true`；判据里的 `already_skipped` 短路，天然防循环。
5. 每趟连接最多重试 1 次（计数器随「开始连接」重置）。

### 一处必须小心的清理语义

原来负责清记录的是 netwatch 的换网分支，已经删除。现在 `clear_dtls_state` 只在两处调用：`vpn_check_network`（已连接且出口变化）与 worker 里「这趟没跳过也没被拖慢」。**本单的重试路径绝不能调用它**，否则第二趟又不会带 `--no-dtls`，形成重连死循环，代码里要注明原因。

`run_tunnel` 末尾还有一句「这趟既没跳过 DTLS、也没被拖慢，说明本网络 DTLS 可用，把记录清掉」。重试后第二趟 `dtls_skipped = true`，不会命中这句，记录能留到下次。

### 常量与日志

```rust
/// 收到 DTLS 失败信号后，再给 openconnect 这么多时间把隧道配好；仍没配好才重连。
const DTLS_RETRY_AFTER: Duration = Duration::from_secs(2);
```

```
[隧道] DTLS 握手在 680ms 内失败，2 秒内未配置隧道 → 改用 --no-dtls 重连一次
[隧道] 上次 DTLS 拖慢了连接（UDP 多半被拦），本次跳过 DTLS 以加快连接；24 小时后会重新尝试
```

第二行与现有代码一致，本轮不改代码。

## 平台边界（AGENTS.md §7）

- DTLS 是 openconnect 自身行为，两端完全一致；这次**不新增任何 `cfg(target_os)`**。
- 改动落在 `vpn/worker.rs`（存量未拆清单里的文件），但改的是平台无关逻辑，不往里加平台分支——符合「禁止在共享文件里继续新增平台分支」。
- 不碰 `vpn/platform/macos.rs` / `windows.rs` / `split/`。

## 验收

| 场景 | 期望 |
| --- | --- |
| 首连接（删掉 `dtls.state` 后重连） | CSTP → 配置完成 ≤ 3s，总耗时 ≤ 5s（现在 14.2s） |
| 第二趟连接 | ≈1.4s，不触发第二次重连 |
| UDP 可用的网络 | 不重连，行为与现在一致 |
| 已连接时点「检查网络」且出口变化 | 记录被清掉，重拨时重新尝试 DTLS |
| 回归 | `cargo test --lib` 绿；`pnpm build` 绿 |

## 测试

- 单测：`should_retry_without_dtls` 的真值表（未见失败 / 已跳过 / 已配置 / 未到 2 秒 → false；条件齐备 → true）。
- 单测：`dtls.state` 写入后 `dtls_blocked()` 为真，`clear_dtls_state()` 后为假（已有，确认不回归）。
- 实机：删掉会话目录里的 `dtls.state` → 连接一次 → 用 `worker.log` 的 `[耗时]` 行对比 `CSTP 已连接` 与 `隧道配置完成（脚本）` 两行的时间差。
- **本机验不到的部分**：UDP 真的可用的网络里「不重连」这条路径。按 AGENTS.md §7 留 `TODO(platform-verify:macos)`：验证步骤写清（在放行 UDP 的网络里连接一次，确认日志里没有重连、`dtls_skipped` 为 false），期望「首连接 ≤ 5s 且无重连」。

## 风险

- **误判**：UDP 只是偶发抖动时，本次连接会白丢 UDP 通道（只影响吞吐，不影响可用）。兜底是 24 小时 TTL 与「检查网络」在出口变化时的主动清理，不会长期锁死。
- **多一次认证**：服务端会看到一次快速重登（第一趟在配置隧道前就被杀掉）。ocserv / AnyConnect 一般允许多会话，但这是新增的行为，验收时要看服务端是否踢线。
- **不生效的网络形态**：只在「openconnect 报 DTLS 失败 / 空转」时才有用；如果某种网络 UDP 静默到连失败行都不打印，就退回到现有的「配置隧道前等 ≥5 秒」记忆路径，行为与今天一致（只是不会更快）。

## 不做的事

- 不自造 DTLS ClientHello 探测（理由见上）。
- 不默认加 `--no-dtls`（会永久失去 UDP 吞吐，且要加界面开关）。
- 不改 `dtls.state` 的 TTL / 网络指纹策略（本次不扩大改动面）。

## 追加（2026-12-01，实机日志推翻了「只在报错后才换路」这条假设）

实机 17:27 那一趟：`CSTP connected` 在 T+7.9 秒，openconnect 直到 T+19.9 秒才吐出
`DTLS handshake failed: Resource temporarily unavailable` —— 中间 12 秒它卡在阻塞式
DTLS 握手里，**日志里一个字都没有**。原判定要求「先见到失败行，再等 2 秒」，等于
把 12 秒白等和随后一整趟重连（快照 2.7 秒 + 启动 + 认证 + 脚本 2.4 秒）叠在一次连接里，
总耗时 36 秒，其中 26 秒是这两段。

改动：

- 判定改成按时间量，不再依赖报错文字。见到失败行仍给 2 秒重传机会（原逻辑）；
  没见到失败行时，从 `CSTP connected` 起等满 5 秒还没开始配置隧道就直接换路 ——
  正常网络里这段是 1~3 秒，5 秒留了三倍余量。
- 换路那一趟**沿用上一趟的网络快照**：重连只隔几秒，网络不会变，重查一次要 2~3 秒。
  只有 DTLS 这条路径复用；换网 / 重拨仍然重新采集（那是真的换了网络）。

预期（同一台机器）：首连接从 36 秒降到约 23 秒——省掉白等的 7 秒和重连里的快照 2.7 秒，
剩下的 23 秒是「启动 + 快照 3.1 + 认证 1.5 + 脚本 2.3 + 布线 6.3 + 就绪 2」的固有开销，
不是 DTLS 造成的；24 小时内后续连接本来就跳过 DTLS，不受影响。
