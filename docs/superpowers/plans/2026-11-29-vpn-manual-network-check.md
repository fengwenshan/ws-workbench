# VPN「检查网络」实施计划

> 实施记录（Task 3 完成后补）：命令的最终实现与本文件最初的草稿有四处差异，以代码为准（`src-tauri/src/vpn/commands.rs` 的 `vpn_check_network` / `NetworkCheck`）：
> 1. 命令是 `#[tauri::command(async)]`（同步函数体，Tauri 丢到阻塞线程池），避免采集 + 2 秒探活卡住主线程；
> 2. 锁里只 `runtime.session.clone()`，`status_after_liveness` 与 `read_request` 都在锁外执行；
> 3. `read_request` 失败直接返回 `Err("读取连接参数失败：…")`，不再静默当成「没有服务端地址」；
> 4. `healthy` 按设计三态映射：`Reachable → Some(true)`、`Unreachable → Some(false)`、`Unresolved → None`；没有基线时 `reason` 用单独一句，`should_redial` 时保留探活结论；
> 5. 出口三件套映射抽到 `route::apply_physical_exit`，`worker::take_snapshot` 与 `netcheck::current_exit` 共用；`reason` 与 `detail` 用 `；` 拼接。
>
> 下面 Step 2 的代码块是最初草稿，已过时，不要照抄。

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 把 VPN 详情页没用的「检测」按钮换成「检查网络」：只在连接成功后出现，点击后比对连接时的网络基线并探活隧道，需要时在新网络上重新拨号；同时删除 worker 的后台换网自动重连。

**Architecture:** 判定逻辑放进新的平台无关模块 `vpn/netcheck.rs`（比对 + TCP 探活 + 决策，全部可单测）；主进程加命令 `vpn_check_network` 只做判定并返回结果，重拨由前端用现有 `disconnect()` + `connect()` 完成；`vpn/netwatch.rs` 及其在 worker 里的轮询/重启分支整体删除。

**Tech Stack:** Rust 2021（Tauri 2，命令 + serde）、Vue 3.5 + TypeScript、ant-design-vue 的 `message` 提示。

**设计文档：** `docs/superpowers/specs/2026-11-29-vpn-manual-network-check-design.md`

---

## 文件结构

| 文件 | 动作 | 职责 |
| --- | --- | --- |
| `src-tauri/src/vpn/netcheck.rs` | 新建 | 比对基线、TCP 探活、决策；(纯逻辑 + 单测) |
| `src-tauri/src/vpn/mod.rs` | 修改 | 注册 `netcheck`，删除 `netwatch` |
| `src-tauri/src/vpn/netwatch.rs` | 删除 | 不再需要后台换网检测 |
| `src-tauri/src/vpn/worker.rs` | 修改 | 删除 netwatch 字段/轮询/换网重启分支；移出 `network_exit_changed` |
| `src-tauri/src/vpn/commands.rs` | 修改 | 新增 `NetworkCheck` 载荷与 `vpn_check_network` 命令 |
| `src-tauri/src/lib.rs` | 修改 | 注册新命令 |
| `src/types/vpn.ts` | 修改 | 新增 `NetworkCheck` 类型 |
| `src/composables/useVpn.ts` | 修改 | 新增 `checkNetwork()` 与两段 loading 状态 |
| `src/components/vpn/VpnPanel.vue` | 修改 | 按钮文案、`v-if`、loading、结果提示 |
| `docs/features.md` | 修改 | 行为描述：自动换网重连 → 手动「检查网络」 |

---

### Task 1: `netcheck.rs` 的基线比对

**Files:**
- Create: `src-tauri/src/vpn/netcheck.rs`
- Modify: `src-tauri/src/vpn/mod.rs:44-58`（模块声明）

- [ ] **Step 1: 先写失败的测试**

创建 `src-tauri/src/vpn/netcheck.rs`：

```rust
//! 「检查网络」的判定：连接时基线 vs 当前出口、隧道探活、要不要重拨。
//!
//! 平台无关：比对只看快照字段，探活是一次普通 TCP 连接，两端实现一致。
//! 判定放在这里而不是 `worker.rs`：worker 只负责跑隧道，判定由主进程在命令里
//! 同步执行（`commands::vpn_check_network`），这里只放能单测的纯逻辑。

use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

use super::models::NetworkSnapshot;

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot(alias: &str, gateway: &str, index: u32) -> NetworkSnapshot {
        NetworkSnapshot {
            default_gateway: gateway.to_string(),
            default_if_index: index,
            default_if_alias: alias.to_string(),
            local_subnets: vec![],
        }
    }

    /// 换 Wi-Fi：新网段对应新网关，必须判定为「出口变了」。
    #[test]
    fn switching_wifi_network_is_detected() {
        let before = snapshot("WLAN", "192.168.1.1", 12);
        let after = snapshot("WLAN", "10.0.0.1", 12);
        assert!(baseline_changed(&before, &after), "网关变了就是换网");
    }

    /// 同一网关换到了另一块网卡（有线插上、Wi-Fi 退居备用）也算换网。
    #[test]
    fn switching_interface_with_same_gateway_is_detected() {
        let before = snapshot("WLAN", "192.168.1.1", 12);
        let after = snapshot("以太网", "192.168.1.1", 7);
        assert!(baseline_changed(&before, &after));
    }

    /// 隧道网卡自己上下线、DHCP 续租不改默认出口。
    #[test]
    fn tunnel_churn_is_not_a_network_switch() {
        let same = snapshot("WLAN", "192.168.1.1", 12);
        assert!(!baseline_changed(&same, &same));
        // macOS 没有接口索引（恒为 0），网关没变就不算换网
        let mac_before = snapshot("en0", "192.168.1.1", 0);
        let mac_after = snapshot("en0", "192.168.1.1", 0);
        assert!(!baseline_changed(&mac_before, &mac_after));
    }

    /// 两份快照都没拿到物理默认出口时，空网关不应被当成「变了」。
    #[test]
    fn missing_gateway_on_both_sides_is_not_a_change() {
        let before = NetworkSnapshot::default();
        let after = NetworkSnapshot::default();
        assert!(!baseline_changed(&before, &after));
    }
}
```

同时在 `src-tauri/src/vpn/mod.rs` 的模块声明里加一行（放在 `pub mod netstate;` 之前）：

```rust
pub mod netcheck;
```

- [ ] **Step 2: 跑测试确认失败**

Run: `cd src-tauri && cargo test --lib netcheck`
Expected: 编译失败，报 `cannot find function 'baseline_changed' in this scope`

- [ ] **Step 3: 写最小实现**

在 `netcheck.rs` 的 `use` 与 `#[cfg(test)]` 之间插入：

```rust
/// 出口是否相对基线发生了变化。
///
/// 判据与原来 worker 里的换网比对一致：网关变了，或者两块快照都拿得到接口索引
/// 且不同。macOS 的接口索引恒为 0（`netstat` 那侧没有该字段），所以 mac 上实际
/// 只看网关 —— 同名 Wi-Fi 换 AP 这类「网关没变但链路断了」的情况由探活兜底。
pub fn baseline_changed(before: &NetworkSnapshot, after: &NetworkSnapshot) -> bool {
    if before.default_gateway.is_empty() && after.default_gateway.is_empty() {
        return false;
    }
    if before.default_gateway != after.default_gateway {
        return true;
    }
    if before.default_if_index != 0
        && after.default_if_index != 0
        && before.default_if_index != after.default_if_index
    {
        return true;
    }
    false
}
```

- [ ] **Step 4: 跑测试确认通过**

Run: `cd src-tauri && cargo test --lib netcheck`
Expected: `test result: ok. 4 passed`

- [ ] **Step 5: 提交**

```bash
git add src-tauri/src/vpn/netcheck.rs src-tauri/src/vpn/mod.rs
git commit -m "feat(vpn): 新增 netcheck 模块，先把换网比对从 worker 里搬出来并补单测"
```

---

### Task 2: 探活与决策

**Files:**
- Modify: `src-tauri/src/vpn/netcheck.rs`

- [ ] **Step 1: 先写失败的测试**

把下面 4 个测试加进 `netcheck.rs` 的 `mod tests` 末尾：

```rust
    #[test]
    fn decide_always_redials_when_network_changed() {
        assert_eq!(decide(true, None), (true, "网络出口已变化"));
    }

    #[test]
    fn decide_redials_when_probe_fails() {
        assert_eq!(decide(false, Some(ProbeOutcome::Unreachable)).0, true);
    }

    #[test]
    fn decide_does_nothing_when_probe_ok() {
        assert_eq!(decide(false, Some(ProbeOutcome::Reachable)).0, false);
    }

    #[test]
    fn decide_stays_quiet_when_probe_unresolved() {
        assert_eq!(
            decide(false, Some(ProbeOutcome::Unresolved)).0,
            false,
            "解析失败属于结果未知，不能据此重拨"
        );
    }

    /// 探活：本地起一个监听就算通；关掉之后同一个端口必然连不上。
    #[test]
    fn probe_reports_reachable_and_unreachable() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        assert_eq!(
            probe_server(&addr, Duration::from_millis(500)),
            ProbeOutcome::Reachable
        );
        drop(listener);
        assert_eq!(
            probe_server(&addr, Duration::from_millis(500)),
            ProbeOutcome::Unreachable
        );
    }

    /// 域名解析不出来时不能报「不通」，否则 DNS 抖动会触发无谓重拨。
    #[test]
    fn probe_reports_unresolved_for_bad_host() {
        assert_eq!(
            probe_server("nonexistent.invalid:443", Duration::from_millis(300)),
            ProbeOutcome::Unresolved
        );
    }
```

- [ ] **Step 2: 跑测试确认失败**

Run: `cd src-tauri && cargo test --lib netcheck`
Expected: 编译失败，报 `cannot find function 'decide' / 'probe_server' / type 'ProbeOutcome'`

- [ ] **Step 3: 写实现**

在 `baseline_changed` 之后插入：

```rust
/// 探活结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProbeOutcome {
    /// TCP 连上了：隧道链路可用
    Reachable,
    /// 连不上或超时：隧道多半已经死了
    Unreachable,
    /// 域名解析不出来：结果未知，不据此重拨
    Unresolved,
}

/// 对这次连接实际使用的 server（形如 `vpn.example.com:1218`）做一次 TCP 探活。
pub fn probe_server(server: &str, timeout: Duration) -> ProbeOutcome {
    let Ok(mut addrs) = server.to_socket_addrs() else {
        return ProbeOutcome::Unresolved;
    };
    let Some(addr) = addrs.next() else {
        return ProbeOutcome::Unresolved;
    };
    match TcpStream::connect_timeout(&addr, timeout) {
        Ok(_) => ProbeOutcome::Reachable,
        Err(_) => ProbeOutcome::Unreachable,
    }
}

/// 判定要不要拨号，并给一句用于日志的说明。
///
/// `probe` 为 `None` 有两种含义：网络已经变了（不必探），或者拿不到服务端地址。
/// 前者由 `changed` 区分，后者落到「缺少服务端地址」这条分支，不会误重拨。
pub fn decide(changed: bool, probe: Option<ProbeOutcome>) -> (bool, &'static str) {
    if changed {
        return (true, "网络出口已变化");
    }
    match probe {
        Some(ProbeOutcome::Unreachable) => (true, "隧道探活失败"),
        Some(ProbeOutcome::Unresolved) => (false, "服务端域名解析失败，结果未知，不重拨"),
        Some(ProbeOutcome::Reachable) => (false, "网络未变化，隧道正常"),
        None => (false, "缺少服务端地址，跳过探活"),
    }
}
```

- [ ] **Step 4: 跑测试确认通过**

Run: `cd src-tauri && cargo test --lib netcheck`
Expected: `test result: ok. 10 passed`（4 + 6）

- [ ] **Step 5: 提交**

```bash
git add src-tauri/src/vpn/netcheck.rs
git commit -m "feat(vpn): netcheck 补 TCP 探活与决策，解析失败不触发重拨"
```

---

### Task 3: 命令 `vpn_check_network`

**Files:**
- Modify: `src-tauri/src/vpn/netcheck.rs`（新增 `current_exit`；按上一步代码评审补两处小修）
- Modify: `src-tauri/src/vpn/commands.rs`（在 `vpn_get_snapshot` 之后新增命令）
- Modify: `src-tauri/src/lib.rs:1466`（注册命令）

- [ ] **Step 0: 先补两处探活的小修（Task 2 代码评审结论）**

1. `probe_server` 里每个地址最多只拿「剩余预算 / 待试地址数」（下限 250ms），避免第一个地址
   黑洞化后吃满整个预算、后面的地址根本没机会试；若因为解析耗尽预算而一个地址都没试，
   返回 `Unresolved`（`detail = "解析耗尽了探活预算"`），不要报成 `Unreachable`。
2. `decide` 里 `Unresolved` 的文案改成「探活结果未知（地址或解析异常），不重拨」，与枚举
   实际含义一致（地址非法 / 解析失败 / 解析超时都会走到这里）。
3. 跑 `cd src-tauri && cargo test --lib netcheck`，全绿后再进入 Step 1。

- [ ] **Step 1: 给 `netcheck` 增加当前出口采集**

在 `netcheck.rs` 的 `use` 区补一行：

```rust
use super::route;
```

在 `probe_server` 之前插入：

```rust
/// 当前物理默认出口。字段与连接时 `worker::take_snapshot` 写进 `status.snapshot`
/// 的那份一致，比对才有意义（只要网关 / 索引 / 别名，不需要直连网段）。
pub fn current_exit() -> NetworkSnapshot {
    let (_interfaces, routes, metrics) = super::netquery::capture();
    let mut snapshot = NetworkSnapshot::default();
    if let Some(physical) = route::pick_physical_default(&routes, &metrics) {
        snapshot.default_gateway = physical.next_hop.clone();
        snapshot.default_if_index = physical.index;
        snapshot.default_if_alias = physical.alias.clone();
    }
    snapshot
}
```

- [ ] **Step 2: 加命令**

在 `commands.rs` 的 `vpn_get_snapshot` 函数之后插入：

```rust
/// 「检查网络」的结果（见 docs/superpowers/specs/2026-11-29-vpn-manual-network-check-design.md）
#[derive(serde::Serialize)]
pub struct NetworkCheck {
    /// 出口是否相对连接时的基线变了
    pub changed: bool,
    /// 探活结果；`changed` 为 true 时不探，给 None
    pub healthy: Option<bool>,
    /// 是否需要重新拨号
    pub should_redial: bool,
    /// 给日志的一句话（界面按 changed / healthy 自己挑文案）
    pub reason: String,
    /// 连接时的基线出口
    pub before: Option<NetworkSnapshot>,
    /// 当前出口
    pub after: NetworkSnapshot,
}

/// 探活超时：VPN 服务器在同一网络内，2 秒足够区分「通」和「链路已死」。
const NETWORK_PROBE_TIMEOUT: Duration = Duration::from_secs(2);

/// 检查当前网络相对连接时是否变化、隧道是否还活着。
///
/// 只做判定，重拨由前端用 `vpn_disconnect` + `vpn_connect` 完成：那条路径的
/// 状态流转、提示、失败处理都已经测过，没必要在这里再走一遍 worker 的生命周期。
#[tauri::command]
pub fn vpn_check_network(state: State<'_, VpnState>) -> Result<NetworkCheck, String> {
    let (status, server) = {
        let runtime = state.0.lock().map_err(|_| "内部状态锁定失败".to_string())?;
        let status = status_after_liveness(&runtime.session);
        let server = runtime
            .session
            .read_request()
            .ok()
            .map(|request| request.server);
        (status, server)
    };
    if status.phase != VpnPhase::Connected {
        return Err("VPN 未连接，没有可比对的基线".to_string());
    }

    let after = netcheck::current_exit();
    let before = status.snapshot.clone();
    let changed = before
        .as_ref()
        .map(|baseline| netcheck::baseline_changed(baseline, &after))
        .unwrap_or(false);

    // 网络变了就不必再探活：结论已经是「要重拨」，多一次连接只会拖慢响应。
    let probe = if changed {
        None
    } else {
        server
            .as_deref()
            .map(|address| netcheck::probe_server(address, NETWORK_PROBE_TIMEOUT))
    };
    let outcome = probe.as_ref().map(|report| report.outcome);
    let (should_redial, reason) = netcheck::decide(changed, outcome);
    // 探活的失败原因（解析超时 / 连接被拒 / 地址非法）要进日志，否则现场只看到
    // 一句「隧道探活失败」，不知道该查 DNS 还是查服务器。
    let detail = probe
        .as_ref()
        .map(|report| report.detail.as_str())
        .unwrap_or("");
    let reason = if detail.is_empty() {
        reason.to_string()
    } else {
        format!("{reason}（{detail}）")
    };
    Ok(NetworkCheck {
        changed,
        healthy: probe
            .as_ref()
            .map(|report| report.outcome == netcheck::ProbeOutcome::Reachable),
        should_redial,
        reason,
        before,
        after,
    })
}
```

在 `commands.rs` 顶部 `use crate::vpn::{elevate, notify, platform};` 改成：

```rust
use crate::vpn::{elevate, netcheck, notify, platform};
```

- [ ] **Step 3: 注册命令**

在 `src-tauri/src/lib.rs` 的 `vpn::commands::vpn_get_snapshot,` 之后加一行：

```rust
            vpn::commands::vpn_check_network,
```

- [ ] **Step 4: 编译并跑单测**

Run: `cd src-tauri && cargo test --lib`
Expected: 编译通过，全部测试 ok（数量比改动前多 10 个）

- [ ] **Step 5: 提交**

```bash
git add src-tauri/src/vpn/netcheck.rs src-tauri/src/vpn/commands.rs src-tauri/src/lib.rs
git commit -m "feat(vpn): 加 vpn_check_network 命令，比对基线并按需探活"
```

---

### Task 4: 删除后台自动换网检测

**Files:**
- Delete: `src-tauri/src/vpn/netwatch.rs`
- Modify: `src-tauri/src/vpn/mod.rs`（模块声明与说明）
- Modify: `src-tauri/src/vpn/worker.rs`

- [ ] **Step 1: 删除模块声明与文件**

`src-tauri/src/vpn/mod.rs`：

1. 删掉 `pub mod netwatch;` 这一行；
2. 删掉模块清单里这一行注释：

```rust
//! - `netwatch`    网络出口变更通知（Windows 地址变更回调 / macOS 2s 定时轮询，换网后触发重连）
```

执行：

```bash
git rm src-tauri/src/vpn/netwatch.rs
```

- [ ] **Step 2: 清理 worker 的字段与初始化**

`src-tauri/src/vpn/worker.rs` 里删除这些成员与初始化：

```rust
    /// 网络出口变更通知（Windows 地址回调 / macOS 2s 轮询；没有时保持原来的 15s 路由守护）
    netwatch: Option<crate::vpn::netwatch::Watcher>,
    /// 上次处理过的变更代号
    net_generation: u64,
    /// 换网后需要重连：主循环看到就撤布线、重新拉起 openconnect
    restart_requested: bool,
```

```rust
    /// 上次拍网络快照的时刻。快照要起好几次 PowerShell（实测 5~6 秒），
    /// 换网比对不能连着拍。
    last_snapshot_at: Instant,
```

构造函数 `fn new(...)` 里删除：

```rust
        let netwatch = crate::vpn::netwatch::spawn();
        let net_generation = netwatch
            .as_ref()
            .map(|watcher| watcher.generation())
            .unwrap_or(0);
```

以及 `Worker { ... }` 里的 `netwatch,` / `net_generation,` / `restart_requested: false,` / `last_snapshot_at: Instant::now(),` 四行。

- [ ] **Step 3: 删除轮询、比对函数与换网重启分支**

1. 删除整个 `fn poll_network_change(&mut self) { ... }`（从它的文档注释开始，到函数结尾）；它上方的注释块一并删掉。
2. 主循环里删掉这一行调用：

```rust
            self.poll_network_change();
```

3. 删除换网重启分支（含它上面那段注释）：

```rust
            // 换网后原隧道已经不成立：先把这趟的布线收干净，再交给外层按新出口重连。
            // 不能只重装路由就算完 —— openconnect 的 TCP 连接绑在旧地址上，
            // 它自己空闲时根本察觉不到链路已断（现场：状态一直「已连接」，内网全不通）。
            if self.restart_requested {
                self.restart_requested = false;
                self.log("[网络] 换网后原隧道已失效，断开并按新出口重连");
                let _ = child.kill();
                let _ = child.wait();
                self.drain_output(&rx);
                self.cleanup_routes();
                // 换网了：新网络可能放行 UDP，DTLS 记录要清掉，让下一趟重新探测
                self.session.clear_dtls_state();
                self.set_phase(VpnPhase::Connecting, "网络已切换，正在按新出口重连");
                return TunnelRun::Restart;
            }
```

4. `take_snapshot()` 结尾删掉这一行：

```rust
        self.last_snapshot_at = Instant::now();
```

5. 删除 `fn network_exit_changed(...)` 与它上方的文档注释；它下面的单测（`switching_wifi_network_is_detected` 等 4 个）已经在 Task 1 搬进 `netcheck.rs`，这里一并删除。

- [ ] **Step 4: 保留 Restart 枚举并标注用途**

`TunnelRun` 的 `Restart` 变体先保留（下一单 DTLS 首连接重试要用），给它加上标注，避免 dead_code 警告：

```rust
    /// 换网导致这趟隧道不成立：布线已回收，外层按新出口重连。
    ///
    /// 后台换网检测已经移除（见 2026-11-29-vpn-manual-network-check-design.md），
    /// 目前没有生产者；紧接着的 DTLS 首连接重试会用它，见
    /// 2026-11-29-vpn-dtls-first-connect-design.md。
    #[allow(dead_code)]
    Restart,
```

同时把 `run_openconnect` 里失败文案里的「换网后」去掉：

```rust
                        return self.fail(&format!(
                            "连续 {} 次重连都没能连上，请检查网络后手动重新连接",
                            MAX_NETWORK_RESTARTS
                        ));
```

```rust
                    self.log(&format!(
                        "[网络] 第 {} 次重连（最多 {} 次）",
                        attempt, MAX_NETWORK_RESTARTS
                    ));
```

- [ ] **Step 5: 确认没有残留引用**

Run: `grep -rn "netwatch\|restart_requested\|net_generation\|last_snapshot_at\|network_exit_changed" src-tauri/src`
Expected: 无输出

- [ ] **Step 6: 编译并跑单测**

Run: `cd src-tauri && cargo test --lib`
Expected: 编译无 warning，全部测试 ok

- [ ] **Step 7: 提交**

```bash
git add -A src-tauri/src/vpn
git commit -m "refactor(vpn): 删掉后台换网检测，换网改由「检查网络」手动触发"
```

---

### Task 5: 前端类型与 composable

**Files:**
- Modify: `src/types/vpn.ts`
- Modify: `src/composables/useVpn.ts`

- [ ] **Step 1: 加类型**

在 `src/types/vpn.ts` 的 `NetworkSnapshot` 定义之后追加：

```ts
/** 「检查网络」的结果（后端 `vpn_check_network`） */
export interface NetworkCheck {
  /** 出口是否相对连接时的基线变了 */
  changed: boolean
  /** 探活结果；changed 为 true 时不探，为 null */
  healthy: boolean | null
  should_redial: boolean
  /** 后端给日志的一句话 */
  reason: string
  before: NetworkSnapshot | null
  after: NetworkSnapshot
}
```

- [ ] **Step 2: composable 加状态与动作**

`src/composables/useVpn.ts`：

1. 顶部类型导入里加入 `NetworkCheck`：

```ts
import type {
  ConnectorInfo,
  ConnectResult,
  ElevationInfo,
  InstallGuide,
  NetworkCheck,
  NewVpnProfileInput,
  SessionDirInfo,
  VpnPolicy,
  VpnProfile,
  VpnProxyMode,
  VpnRule,
  VpnRuleKind,
  VpnSnapshotPayload,
  VpnStatus,
} from '@/types/vpn'
```

2. 在 `const detecting = ref(false)` 之后加：

```ts
  /** 「检查网络」的比对阶段（含探活） */
  const networkChecking = ref(false)
  /** 已经判定要重拨、正在断开重连 */
  const networkDialing = ref(false)
```

3. 在 `const isConnected = computed(...)` 之后加：

```ts
  /**
   * 「检查网络」的两段 loading：检查中 → 重拨中。
   * 按钮只在连接成功后出现，但这两个阶段要让它继续可见（用户点了要有进度）。
   */
  const networkBusy = computed<'checking' | 'dialing' | null>(() => {
    if (networkDialing.value) return 'dialing'
    if (networkChecking.value) return 'checking'
    return null
  })
```

4. 在 `async function disconnect()` 之后加：

```ts
  /**
   * 检查网络：与连接时的基线比对出口，没变化时再探活隧道。
   * 需要重拨就直接走现有的断开 + 连接，返回判定结果给界面挑提示文案。
   *
   * 失败时抛错（界面负责提示），不在这里吞掉：按钮的 loading 由 finally 收尾。
   */
  async function checkNetwork(): Promise<NetworkCheck> {
    if (!isConnected.value) throw new Error('VPN 未连接，没有可比对的基线')
    networkChecking.value = true
    try {
      const result = await invoke<NetworkCheck>('vpn_check_network')
      pushLog('info', `[检查网络] ${result.reason}`)
      if (!result.should_redial) return result
      networkDialing.value = true
      await disconnect()
      await connect()
      return result
    } finally {
      networkDialing.value = false
      networkChecking.value = false
    }
  }
```

5. 导出对象里，在 `detecting,` 之后加：

```ts
    networkBusy,
```

在行为区（`refreshConnectors,` 之后）加：

```ts
    checkNetwork,
```

- [ ] **Step 3: 类型检查**

Run: `pnpm build`
Expected: `vue-tsc --noEmit` 通过（此时按钮还没改，功能已可用）

- [ ] **Step 4: 提交**

```bash
git add src/types/vpn.ts src/composables/useVpn.ts
git commit -m "feat(vpn): 前端接入检查网络，检查中与重拨中两段 loading"
```

---

### Task 6: 按钮改造

**Files:**
- Modify: `src/components/vpn/VpnPanel.vue:616-624`（原「检测」按钮）
- Modify: `src/components/vpn/VpnPanel.vue` 的 `<script setup>`（加处理函数）

- [ ] **Step 1: 加处理函数**

在 `async function handleConnect()` 之后插入：

```ts
/** 「检查网络」：只在连接成功后可见；查完需要重拨时由 composable 断开重连 */
async function handleCheckNetwork() {
  if (!vpn.isConnected || vpn.networkBusy) return
  try {
    const result = await vpn.checkNetwork()
    if (!result.should_redial) {
      // 没有连接基线时 changed 也是 false，不能一律说「网络未变化」
      message.success(result.before ? '网络未变化，隧道正常' : '没有连接基线，探活通过')
      return
    }
    message.info(result.changed ? '网络已切换，正在重新拨号' : '隧道已失效，正在重新拨号')
  } catch (err: any) {
    message.error(`检查网络失败：${err}`)
    vpn.pushLog('error', `检查网络失败：${err}`)
  }
}
```

- [ ] **Step 2: 替换按钮**

把原来的：

```html
              <button
                class="btn btn-secondary"
                :disabled="vpn.detecting"
                @click="vpn.refreshConnectors()"
              >
                {{ vpn.detecting ? '检测中…' : '检测' }}
              </button>
```

换成：

```html
              <!-- 只在连接成功后出现：未连接时没有基线可比，这里整颗按钮不渲染 -->
              <button
                v-if="vpn.isConnected || vpn.networkBusy"
                class="btn btn-secondary"
                :disabled="vpn.networkBusy !== null || !vpn.canControl"
                :aria-busy="vpn.networkBusy !== null"
                @click="handleCheckNetwork"
              >
                <span v-if="vpn.networkBusy !== null" class="btn-spinner" aria-hidden="true" />
                {{
                  vpn.networkBusy === 'checking'
                    ? '检查中…'
                    : vpn.networkBusy === 'dialing'
                      ? '重拨中…'
                      : '检查网络'
                }}
              </button>
```

- [ ] **Step 3: 清理已不再使用的引用**

Run: `grep -n "detecting" src/components/vpn/VpnPanel.vue src/composables/useVpn.ts`
Expected: `VpnPanel.vue` 里没有 `detecting`；`useVpn.ts` 里只剩 `detecting` 的 ref、`refreshConnectors` 内的赋值和导出（`refreshConnectors` 仍在挂载/切配置时被调用，保留）。

- [ ] **Step 4: 构建**

Run: `pnpm build`
Expected: 通过

- [ ] **Step 5: 提交**

```bash
git add src/components/vpn/VpnPanel.vue
git commit -m "feat(vpn): 「检测」改成「检查网络」，只在连接成功后出现并带两段 loading"
```

---

### Task 7: 文档同步

**Files:**
- Modify: `docs/features.md`
- Modify: `docs/platform.md`（若里面写了换网行为）

- [ ] **Step 1: 找出现有描述**

Run: `grep -rn "换网\|自动重连\|netwatch\|检测" docs/features.md docs/platform.md docs/development.md | head -30`

- [ ] **Step 2: 改 `docs/features.md` 的 VPN 段落**

把「换网自动重连」的描述改成手动语义，并补一段按钮行为：

```markdown
- 换网不会自动重连。连接成功后详情页会出现「检查网络」按钮：点击后比对连接时的
  出口（网关 / 接口索引），变了就在新网络上重新拨号；没变时再对服务端做一次 TCP
  探活，探不通（合盖唤醒、同名 Wi-Fi 换 AP、服务端静默踢线）也重拨；都正常就什么
  都不做，只提示「网络未变化」。
```

- [ ] **Step 3: 改 `docs/development.md` 的未拆清单**

把 `vpn/netwatch.rs` 从「平台代码分离」的存量未拆清单里删掉（文件已删除）。

- [ ] **Step 4: 提交**

```bash
git add docs/features.md docs/development.md docs/platform.md
git commit -m "docs(vpn): 换网改为手动「检查网络」，同步删掉 netwatch 的描述"
```

---

### Task 8: 验证与实机冒烟

**Files:** 无（只跑命令与手工验证）

- [ ] **Step 1: 门槛命令**

```bash
pnpm build
cd src-tauri && cargo test --lib
```

Expected: 两条都绿；`cargo test --lib` 无 warning。

- [ ] **Step 2: 重启开发版（AGENTS.md §1）**

```bash
pgrep -fl "ws-workbench" | grep -i dev || true
# 结束残留的 dev / vite / tauri 进程（不要动正在跑 VPN 的 release 版）
pnpm exec tauri dev
```

注意：**不要用** `pnpm tauri dev`（会被解析成 `tauri dev dev`）。

- [ ] **Step 3: 手工走查四个场景**

| 场景 | 期望 |
| --- | --- |
| 未连接 | 工具栏没有「检查网络」按钮 |
| 已连接、网络未变、隧道正常 | 按钮「检查中…」→ 提示「网络未变化，隧道正常」，连接不断 |
| 换 Wi-Fi（网关变） | 点按钮 → 提示「网络已切换，正在重新拨号」→ 主按钮走断开/连接 → 恢复 |
| 合盖唤醒 / 同名 AP（网关没变、隧道死） | 提示「隧道已失效，正在重新拨号」→ 恢复 |

- [ ] **Step 4: 确认自动重连确实没了**

换网后不点按钮，观察 `~/Library/Application Support/com.ws.workbench/vpn/worker.log`：
Expected: 不再出现 `[网络] 换网后原隧道已失效` 这行。

- [ ] **Step 5: 收尾提交（仅当 Step 3/4 触发代码调整）**

```bash
git add -A
git commit -m "fix(vpn): 检查网络的实机问题修正"
```

---

## 完成标准

- [ ] `cargo test --lib` 绿且无 warning；`pnpm build` 绿
- [ ] `grep -rn "netwatch" src-tauri/src` 无输出
- [ ] 四个实机场景按上表通过
- [ ] `docs/features.md` 不再描述「自动换网重连」
- [ ] 下一单（DTLS 首连接重试）可以基于 `TunnelRun::Restart` 继续，无需回滚本单
