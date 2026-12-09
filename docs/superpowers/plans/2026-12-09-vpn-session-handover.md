# VPN 会话归属与让位实施计划（2026-12-09）

设计文档：`docs/superpowers/specs/2026-12-09-vpn-session-handover-design.md`

- [x] 1. `worker.rs`：新增 `EXIT_SUPERSEDED` 与 `TunnelRun::Superseded`
- [x] 2. `Worker` 锁定 `run_id` / `owner_gui_pid`，新增 `superseded()` / `owner_gui_replaced()`
- [x] 3. `run_tunnel` 忙碌循环：`superseded()` 排在 `parent_lost` 之前，只拆隧道不删会话文件
- [x] 4. `run_openconnect` / `run_session` / `run()` 处理 `EXIT_SUPERSEDED`，不写 status、不删 request
- [x] 5. `check_parent_alive`：下单 GUI pid 变化即收尾
- [x] 6. 正常停止路径：`remove_control_files` / `scrub_request` 加 `!superseded()` 保护
- [x] 7. `session.rs`：`worker.idle` 标记（`mark_idle` / `clear_idle` / `is_idle`）
- [x] 8. `worker.run()`：进入空闲前标记、接到请求即清；`run_session` 入口也清
- [x] 9. `commands.rs`：复用判定改用 `worker.idle`，并在 `prepare()` **之前**取 `idle_before`
- [x] 10. 单测 5 条（run.id 让位 / 无 run.id 不误判 / GUI pid 变化 / 无记录不误判 / idle 标记）
- [x] 11. `cargo test --lib` 绿（809 passed）
- [x] 12. `pnpm build` 绿
- [x] 13. docs 同步（`features.md` + 设计文档）
- [x] 14. 真机验证（macOS，2026-12-09）
  - 开发版连接：`[启动] 复用已在运行的提权 worker`，未重新提权；隧道 1 条
  - 强杀开发版 GUI（模拟界面崩溃/重启）：隧道 1 → 0，worker 写
    「主进程已退出（PID 已消失），自动收尾并退出」，路由全部回收
  - 全程只有一个带 VPN 地址的 utun，没有新增第二条
  - 注：本机同时装有 Cisco AnyConnect，它的 `utun4`/`vpnagentd` 会被误认为
    我们的残留；判定归属要看 `worker.log` 的 `tundev` 与 `status.json`
