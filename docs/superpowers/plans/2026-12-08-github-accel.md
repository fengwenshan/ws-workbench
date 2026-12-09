# GitHub 加速实施计划（2026-12-08）

设计文档：`docs/superpowers/specs/2026-12-08-github-accel-design.md`

- [x] 1. 后端骨架：`src-tauri/src/github/`（mod.rs 域名表/类型 + lib.rs 声明）
- [x] 2. `block.rs`：标记块生成/移除/合并 + 单测
- [x] 3. `fallback.rs`：内置兜底 IP 快照（自 github-hosts.txt）
- [x] 4. `doh.rs`：DoH 解析 + JSON 纯逻辑单测
- [x] 5. `probe.rs`：钉 IP 实测 + 排序/校验纯逻辑单测
- [x] 6. `commands/github.rs`：4 命令 + mod.rs 导出 + lib.rs 注册
- [x] 7. `cargo test --lib` 绿（804 通过，含 github 24 条）
- [x] 8. 前端 `src/api/github.ts` + `src/types/github.ts` 类型化封装
- [x] 9. `GithubPanel.vue` + CleanerPanel 页签接入（系统 → GitHub 加速）
- [x] 10. `pnpm build` 绿
- [ ] 11. 重启应用手工验证全流程（测速/应用/移除）
- [ ] 12. docs 同步 + 删除仓库根脚本与 txt + 提交
