# VPN 会话归属与让位——一个连接请求只能有一条隧道

日期：2026-12-09
状态：已实施
范围：`vpn/worker.rs`、`vpn/session.rs`、`vpn/commands.rs`；两个平台同一套逻辑

## 背景

macOS 上为了免去每次连接都输管理员密码，worker 会在两次连接之间保持存活
（`elevate::worker_reuse_supported()`）。这个复用机制引入了三个互相放大的缺陷，
最终现场表现是「一个连接请求、十几条隧道」：

- `openconnect` 进程 10 个，`utun4` ~ `utun13` 全部带 `192.168.13x.x` 地址；
- `192.168.6.115/32` 的路由挂在第 7 个会话的 `utun10` 上，而 `status.json` 说是
  `utun13`、`ip-routes.txt` 说是 `utun6`；
- `script.log` 里 10 段 `reason=connect`，同一份日志被多个 worker 交叉写入
  （`T+0ms` / `T+55s` / `T+4.9h` / `T+34h` 等不同基线并存，还有一次
  `写状态失败: 替换 status.json 失败: os error 2` 的竞态）。

### 三个根因

1. **忙碌期的 worker 不看新请求。** `run_tunnel` 的主循环只轮询 `stop.flag`、
   `restart.flag` 与心跳，从不比较 `run.id`。主进程发起第二次连接时，旧 worker
   继续抱着自己的隧道跑，新请求只能由另一个进程接。
2. **GUI 的复用判定必然失败。** `idle_worker_reusable` 要求
   `status.json` 里的 `pid` 等于 `worker.info` 里的 pid；但 `vpn_connect` 先调
   `prepare()`，而 `prepare()` 会删掉 `status.json`。于是复用永远返回 false，
   每次连接都重新提权起一个新 worker——而空闲的那个同时也会接走同一份请求，
   两个 worker 抢一份 `request.json`。
3. **worker 认不到「下单的人已经换了」。** 存活判定每次重读 `main.pid`。
   界面重启后新实例写入自己的 pid，旧 worker 看到一个**活着的** pid 就继续干活，
   于是跨 GUI 重启一直活到系统重启。`prepare()` 还会重写 `main.alive`，
   旧 worker 连心跳都不会过期。

断网只是诱因（每次重试都点一次「连接」），不是机制本身。

## 设计

### 会话身份：`run.id`

每次连接 `prepare()` 都写一个新的 uuid。worker 在 `Worker::new` 时**锁定**当时的
值（`Worker::run_id`），之后不重读：

- `superseded()`：`session.run_id() != 锁定的 run_id` 即为「本轮会话已被新连接取代」。
- 锁定值为空（老会话目录、单测）时不判——宁可交给心跳兜底，也不能在升级瞬间
  把用户正在用的隧道拆掉。

### 忙碌期的让位

主循环里 `superseded()` 的判定**排在「主进程没了」之前**：新 GUI 接管时会同时
重写 `main.pid`，两个条件会同时成立，而只有让位这条路不会破坏新会话。

让位动作刻意比正常停止轻：

- 杀掉自己的 `openconnect`、回收自己布的路由与解析器配置；
- **不**删 `request.json` / `mode` / `rules` / `owner.json`——新 worker 正要用它们；
- **不**写 `status.json`——否则会把新 worker 刚写的「连接中」冲成「已断开」；
- 返回 `EXIT_SUPERSEDED`，`run()` 直接退出进程，不回到 `wait_for_next_session`
  去和新 worker 抢请求。

正常停止路径同样加了保护：`remove_control_files()` / `scrub_request()` 只在
`!superseded()` 时执行。

### 下单人绑定

`Worker::owner_gui_pid` 在会话开始时锁定 `main.pid`。`owner_gui_replaced()` 在
pid **发生变化**时判真（而不是「pid 还活着」）：

- 变了 = 下单的界面实例已经不在了，本 worker 收尾退出；
- 没记下（老会话）时不判，交给心跳。

### 空闲标记 `worker.idle`

复用判定改用显式的空闲标记，不再依赖 `status.json`：

- worker 进入 `wait_for_next_session` 前 `mark_idle()`，接到请求 / 退休 / 退出时
  `clear_idle()`；`run_session` 入口也清一次，避免「正在干活却被判成空闲」；
- 主进程在 `prepare()` **之前**问 `idle_worker_reusable`（读 `worker.info`、
  查进程表、看 `worker.idle`），结果存成 `idle_before` 再用；
- `prepare()` **不**清这个标记（它是在 prepare 之后被读的），
  `remove_control_files()` 会清。

这样 macOS 的复用才真正生效：第二次连接不再重新提权，也不会再出现「一个请求两个
worker」。

## 验证

- 新增单测：`superseded_when_run_id_changes`、`superseded_is_false_without_run_id`、
  `owner_gui_replaced_when_pid_changes`、`owner_gui_replaced_is_false_without_recorded_pid`、
  `idle_flag_survives_prepare_but_is_cleared_by_control_cleanup`。
- `cargo test --lib` 809 passed；`pnpm build` 绿。
- 真机验收（macOS）：连一次 → 断开 → 再连，`pgrep -fl openconnect` 必须始终只有
  1 个进程、`ifconfig` 只有 1 个带 VPN 地址的 `utun`；日志里出现
  「拆掉本趟隧道让位」而不是新增一条 `openconnect 已启动`。

## 不在这次范围

- 自动回收历史残留（本次修复只保证**今后**不再叠加）。已叠出来的进程仍需
  `sudo pkill -f openconnect` 或重启系统清一次。
- 日志行加 `[pid]` 前缀：多进程交叉写入时定位靠 `T+` 基线，仍然吃力，后续单独做。
