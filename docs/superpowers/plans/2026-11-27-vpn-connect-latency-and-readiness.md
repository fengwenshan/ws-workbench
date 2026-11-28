# VPN 连接时延与就绪判定（实施计划）

设计：[2026-11-27-vpn-connect-latency-and-readiness-design.md](../specs/2026-11-27-vpn-connect-latency-and-readiness-design.md)

基线（2026-11-27 实测）：点击 → 通知 **42s**，点击 → 可用 **49s**。
加 `--no-dtls` 后点击 → connected **29s**（DTLS 空转 12~20s 被拿掉）。
剩下的 29 秒里，隧道自身地址触发的两次全量快照仍占约 12 秒。

## 阶段 0：先量

- [x] 0.1 真机确认 `--no-dtls`：`Configured as ... DTLS disabled` 紧跟 `CSTP connected`
- [x] 0.2 记录：42s → 29s，隧道/路由/NRPT 正常
- [x] 0.3 数字已写进设计文档「背景」

## 阶段 1：观测（不改行为）

- [x] 1.1 `worker.rs` 增加 `[耗时] T+{ms}` 行（T0 = 进程入口）
- [x] 1.2 主进程侧「点击 → worker 启动」直接在 `started_at` 与 `run.id` 的 mtime 上看得出来（未单独埋点，靠 worker 的 T0 + 点击时刻对账）
- [ ] 1.3 真机跑一次，把分段数字记进本文档「基线」

## 阶段 2：拆分（只搬家，不改行为）

- [x] 2.2 `worker.rs` 的 Windows 诊断 dump → `vpn/netstate/{mod,windows}.rs`，并且成功路径改为异步（失败路径保持同步，进程随后就退）
- [x] 2.1 `vpn/split.rs` → `vpn/split/{mod,windows}.rs`（Windows 侧：NRPT / 缓存扫描 / 主动解析 / 动态 `/32` / 绕过点名）；`macos.rs` 还差，见 2.6
- [ ] 2.2 `vpn/route.rs` → `vpn/route/{mod,common,windows,macos}.rs`
- [x] 2.3 `vpn/worker.rs` 的 Windows 诊断 dump → `vpn/netstate/{mod,windows}.rs`，并且成功路径改为异步（失败路径保持同步，进程随后就退）
- [x] 2.4 `pnpm build` 绿；`cargo test --lib` 694 passed / 0 failed（非提权 shell 下要把 `TEMP`/`TMP` 指到仓库内 `.tmp/test-temp`，否则系统临时目录写入被拒会让一百多个用例假失败，见 AGENTS.md §3）
- [x] 2.5 单独一个 `refactor(vpn):` 提交（`7c5688d`）
- [ ] 2.6 收尾：`split/mod.rs` 里的 macOS 分支（转发器 / `/etc/resolver` / `guard` / `teardown` 的分派）抽成 `split/macos.rs`

> 拆分是纯搬家：`cargo test --lib` 694 passed 与拆分前一致，没有一行行为改动。
> `route.rs` 留在下一批，和阶段 3.4b 一起做——批量下发正好要改它的调用方式。

## 阶段 3：省时（Windows）

- [x] 3.1 DTLS 记忆：`dtls.state` + 会话目录判定 + `--no-dtls`；换网/24h 后重试
- [x] 3.2 netwatch 记 `InterfaceIndex`；隧道自身的变更、以及连接过程中的变更都不做快照；2 秒内不重复拍
- [x] 3.3 `dump_network_state` 挪到 connected 之后异步
- [x] 3.4a 稳态：`sync_dynamic_routes` 只在「有新地址」或每 5 轮复检时才起 PowerShell
- [x] 3.4b 布线批量化（部分）：VPN DNS 的 `/32` + IP 规则合成一次 `ensure_onlink_routes`
      （`split/windows.rs::apply_tunnel_routes_batch`，整批失败才退回逐条）
- [x] 3.4c NRPT 少一次校验查询：写+读回合并成一个脚本；本次连接第一次写不再先读（`cleanup_stale` 已清空）
- [x] 3.4d 快照 3 合 1（`vpn/netquery/`，实机 4.6s → 2.2s；原计划写的 `list_interfaces` / `list_default_routes` / `list_interface_metrics`
      各起一次 PowerShell，实机合计 4.7 秒，是「点连接到握手」那段的大头）
- [ ] 3.5 真机对比阶段 1 的分段数字

## 阶段 4：就绪与通知

- [x] 4.1 `split` 首轮完成置 `ready`，写 `[就绪]` 日志
- [x] 4.2 `status.json` 增加 `ready`；`set_phase` 在非 connected 阶段清零
- [x] 4.3 `notify::Snapshot` 加 `ready`，判据改成「现在 connected 且 ready，之前不是」；5 秒兜底
- [x] 4.4 缓存预热：装 NRPT → 读缓存 → flush → 用快照作第 0 轮
- [x] 4.5 单测：`triggers()` 的 ready 语义（未就绪不发、就绪才发、重复不弹、掉线只报断开）
- [ ] 4.6 真机：通知时刻 ≥ 首个 `/32` 注入时刻

## 阶段 5：收尾

- [ ] 5.1 稳态 PowerShell 调用对比（连接后 30 秒）
- [ ] 5.2 换 Wi-Fi 重连回归
- [ ] 5.3 macOS 侧回归（CI `test-macos`）
- [x] 5.4 同步 `docs/features.md`（通知判据、换网过滤、DTLS 记忆）、`docs/platform.md`（缓存预热顺序）
- [ ] 5.5 按 AGENTS.md §15 过一遍清单
