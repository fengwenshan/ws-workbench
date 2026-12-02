# 实施计划：LANLink 设备身份稳定性

- 依据：`docs/superpowers/specs/2026-12-02-lanshare-identity-stability-design.md`
- 分支：`beta`

## 步骤

- [x] 1. `netinfo`：抽 `keep_interface` 纯函数，`platform_interfaces(include_addressless)` 两平台同签名；
      新增 `NetworkInfo::current_including_addressless()`。
- [x] 2. `netinfo` 单测：`keep_interface` 的四种组合（有地址 / 无地址+像物理+LAA / 无地址+虚拟名 / 开关关闭）。
- [x] 3. `identity`：补虚拟前缀 `vmenet` / `anpi` / `ap` / `nan`；`normalize_mac` 拒绝后 5 字节全 0 的占位值；
      `primary_mac()` 加 addressless 兜底；新增 `is_placeholder_mac`。
- [x] 4. `identity` 单测：占位 MAC 归一化返回 None；en0 无 IPv4 时仍选 en0。
- [x] 5. `mod.rs`：`ensure_fingerprint` 替换占位值；新增 `LanShareState::refresh_identity(app)`；
      `start()` 中调用；补单测。
- [x] 6. `discovery.rs`：本机地址集合变化时调用 `refresh_identity`，变化则推快照。
- [x] 7. `docs/features.md` 局域网分享一节补设备 ID 行为说明。
- [x] 8. 验证：`cargo test --lib`、`pnpm build`、重启应用看设备 ID 与日志。
- [x] 9. 提交（`fix(lanshare): ...`），推送 `beta`。
- [x] 10. `pnpm release:beta`：aarch64 先发，记下 `<base>-beta.<N>`，x86_64 用同一个版本号；
      校验 Gitee 发行版与 `updates/beta/latest.json` 三个平台条目。
