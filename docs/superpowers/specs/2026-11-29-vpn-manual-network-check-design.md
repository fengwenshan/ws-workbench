# VPN「检查网络」——把自动换网检测改成手动

日期：2026-11-29
状态：设计（已评审，待实施）
范围：VPN 详情页工具栏 + worker 的换网检测；两个平台同一套逻辑

## 背景

VPN 详情页工具栏上有一个「检测」按钮，实际只做两件事：`vpn_detect_connectors` 与
`vpn_install_guide`。macOS 与 Windows 现在都固定用安装包内置的 openconnect（安装好就在），
安装引导那段本来就只在 Linux 分支渲染，所以这个按钮在两个平台上点了**没有任何可见变化**，
是纯占位。

同时 worker 里有一套后台换网检测：netwatch（Windows 地址变更回调 / macOS 每 2 秒
`getifaddrs` 轮询）→ 1200ms 聚窗 → 与连接时的快照比对 → 出口变化就自动重连。

这套自动逻辑有两类问题，正是这次要改的原因：

1. **检测不到的情况**（用户已经踩过）：同名 Wi-Fi 换到另一台 AP、合盖唤醒后 TCP 半开、
   服务端静默踢线——这些场景里网卡名、IP、网关全都没变，指纹比对永远判定「没有换网」，
   但隧道已经死了。界面继续显示「已连接」，打开内网打不开。
2. 换网时的自动重连对用户是**不可见、不可控**的行为：连接会在用户没操作的情况下自己断掉重来。

于是把「换网」交给用户显式触发：按钮改名「检查网络」，点击后比对基线 + 探活，
需要时在新网络上重新拨号；后台自动检测整体移除。

## 交互

- 按钮位于 VPN 详情页工具栏原来「检测」的位置，文案 **「检查网络」**。
- **只在连接成功后出现**：`phase === connected` 才渲染（`v-if`），未连接时整颗按钮不存在，
  不是置灰。连接中 / 断开中同样不渲染。
- 点击后两段 loading，操作期间按钮**保持可见**：
  1. 比对阶段：「检查中…」（含探活，通常几百毫秒）
  2. 需要重拨：「重拨中…」，直到新连接建立
  3. 结束后：成功则回到「检查网络」；重拨失败则按钮随连接一起消失
- 结果提示用现有 `message`：
  - 没变化且隧道健康 → `网络未变化，隧道正常`
  - 网络变了 → `网络已切换，正在重新拨号`
  - 网络没变但隧道探不通 → `隧道已失效，正在重新拨号`
  - 重拨失败 → `message.error`，文案带上原因

## 后端：`vpn_check_network`

```rust
#[derive(Serialize)]
pub struct NetworkCheck {
    /// 相对「连接时基线」的出口是否变化
    pub changed: bool,
    /// 探活结果；changed 为 true 时不探，返回 None
    pub healthy: Option<bool>,
    /// 是否需要重新拨号
    pub should_redial: bool,
    /// 给日志用的一句话（界面提示按 changed / healthy 自己挑文案，不复用这句）
    pub reason: String,
    /// 连接时的基线出口（没有基线时为 None）
    pub before: Option<NetworkSnapshot>,
    /// 当前出口
    pub after: NetworkSnapshot,
}
```

判定顺序：

1. 没有活动连接 → 返回错误 `VPN 未连接，没有可比对的基线`（前端按钮此时也不渲染，这里是兜底）。
2. 基线取 `status.snapshot`（连接时 `take_snapshot()` 写入的那份）；没有基线 → 视为
   「无法比对」，跳过比对直接探活。
3. 当前出口用 `netquery::capture()` + `route::pick_physical_default()` 取，与基线比
   （比较逻辑从 `worker.rs::network_exit_changed` 搬过来：网关 + 非零接口索引）。
4. `changed == true` → 不探活，`should_redial = true`；**不改** `dtls.state`，
   重拨直接沿用 `--no-dtls`（新网络同样多半拦 UDP，试探一次要等 12 秒，用户点按钮
   要的是立刻恢复）。
5. `changed == false` → 探活：从会话目录 `request.json` 读**实际在用的** server，
   对它做 TCP 连接，超时 2 秒。
   - 连上 → `healthy = true`，`should_redial = false`
   - 连不上 / 超时 → `healthy = false`，`should_redial = true`
   - 域名解析失败 → `healthy = None`，`should_redial = false`（结果未知时不动，
     避免把 DNS 抖动误判成僵尸隧道）
6. 探活目标必须是 `request.json` 里的 server，不是当前选中的配置：用户可能已经切换了
   选中项但没有重连，基线对的是实际那条隧道。

新增 `src-tauri/src/vpn/netcheck.rs`（平台无关）：

```rust
pub fn baseline_changed(before: &NetworkSnapshot, after: &NetworkSnapshot) -> bool;
pub fn probe_tcp(host: &str, port: u16, timeout: Duration) -> ProbeOutcome; // Ok / Refused / Unresolved
pub fn decide(changed: bool, probe: Option<ProbeOutcome>) -> (bool, &'static str); // (should_redial, reason)
```

## 移除后台自动检测

- 删除 `src-tauri/src/vpn/netwatch.rs` 整个文件；`vpn/mod.rs` 去掉 `pub mod netwatch;`
  与模块清单里那行说明。
- `worker.rs` 删除：`netwatch` 字段与 `spawn()`、`net_generation`、`poll_network_change()`、
  换网触发的重启分支；`MAX_NETWORK_RESTARTS` / `SNAPSHOT_MIN_GAP` / `last_snapshot_at`
  只服务这条路径，逐个确认引用后一并删除。
- **保留**：`TunnelRun::Restart`（已批准的 DTLS 首连接重试要用它）、`take_snapshot()`
  （连接基线与失败诊断）、`network_exit_changed` 的比较逻辑（搬进 `netcheck.rs`）。
- `docs/features.md` 里「换网自动重连」的描述同步改成手动语义；`docs/platform.md`
  若提到换网行为也一并改。

## 前端

- `useVpn.ts`：新增 `checkNetwork()` 与 `networkBusy` 状态（`'checking' | 'dialing' | null`）；
  `refreshConnectors()` 保留（挂载、切换配置时仍调用），只是不再有按钮。
- `VpnPanel.vue`：
  - 按钮 `v-if="vpn.isConnected || vpn.networkBusy"`，按 `networkBusy` 显示
    「检查中…」/「重拨中…」并转圈，禁用条件沿用 `canControl`。
  - 点击流程：`checkNetwork()` → `should_redial` 为真时 `message.info(reason)`，
    再 `disconnect()` → `connect()`；结束后清 `networkBusy`。
- `src/types/vpn.ts`：补 `NetworkCheck` 类型。

## 平台边界（AGENTS.md §7）

- 比对、探活、判定全是平台无关逻辑，放 `netcheck.rs`，**不新增任何 `cfg(target_os)`**。
- 删除 `netwatch.rs` 会同时删掉两端的实现（Windows 回调 / macOS 轮询），不涉及新增平台分支。
- 不碰 `vpn/platform/macos.rs` / `windows.rs`。

## 验收

| 场景 | 期望 |
| --- | --- |
| 未连接 | 工具栏没有「检查网络」按钮 |
| 已连接、网络未变、隧道正常 | 提示「网络未变化，隧道正常」，不断连 |
| 换 Wi-Fi（网关变） | 提示后重拨，在新网络上连通 |
| 合盖唤醒 / 同名 AP（网关没变、隧道死） | 探活失败 → 提示后重拨并恢复 |
| 换网时不点按钮 | worker 不再自动重拨（行为变化，日志里不再有「换网后原隧道已失效」） |
| 只读窗口（VPN 由别的窗口连接） | 按钮禁用（沿用 `canControl`） |

## 测试

- Rust 单测（`netcheck.rs`）：
  - `baseline_changed`：网关相同 → false；网关不同 → true；两侧都空 → false；接口索引 0 不参与比较。
  - `decide`：`(changed=true, _)` → 重拨；`(false, Some(Ok))` → 不动；`(false, Some(Refused))` → 重拨；
    `(false, Some(Unresolved))` → 不动。
  - `probe_tcp`：本地 `TcpListener` 断言连通；关闭监听后断言连不上。
- 删除 `netwatch` 后确认没有残留引用（`grep -rn netwatch src-tauri/src`）。
- 实机：上表前四行各走一遍，对照 `worker.log` 与界面提示。
- 门槛：`cargo test --lib` + `pnpm build`，按 AGENTS.md §1 重启后手工验证。

## 与「DTLS 首连接」那单的顺序

两单都改 `worker.rs` 主循环。**先做本单**：它以删代码为主，先落地冲突更小；
DTLS 重试再基于新的循环结构加分支（它需要的 `TunnelRun::Restart` 本单保留）。

## 不做的事

- 不保留后台自动重连，也不做「只提示不重拨」的中间态（本次明确改成手动）。
- 不加设置开关；不同时保留自动/手动两套语义。
- 不做后台低频探活：僵尸隧道只在用户点「检查网络」时处理。
