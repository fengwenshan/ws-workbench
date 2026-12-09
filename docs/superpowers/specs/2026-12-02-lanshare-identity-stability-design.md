# LANLink 设备身份稳定性设计（替换占位 MAC + 网络就绪后重算）

- 日期：2026-12-02
- 基线：`beta` 分支（`2026-11-16-lan-share-chat-redesign.md` 的后续修复）
- 目标：设备 ID 不再长期停在占位值（如 `02:00:00:00:00:00`），启动瞬间读不到物理网卡时也不把旧值当身份。

## 1. 背景与现场证据

客户机（macOS 物理机，装了 Parallels，运行 1.0.27）设置页的设备 ID 一直是 `02:00:00:00:00:00`，与
`ifconfig` 里 en0 的 `ba:ff:88:5e:3a:a2` 对不上；`lan_share.json` 里存的值也是这个占位值。

排查结论：

1. `git diff v1.0.27 HEAD -- identity.rs netinfo.rs` 为空，客户跑的就是当前代码，不存在版本差异。
2. 该机 `ifconfig` 里**没有任何网卡**的 MAC 是 `02:00:00:00:00:00`，所以它不是"这次选错了网卡"，
   而是**某次更早的启动写入后，再没被覆盖过**。
3. 覆盖不上的原因在 `netinfo` 的物理网卡判定：`looks_physical(name) && is_globally_administered_mac(mac)`。
   macOS 的「私有 Wi-Fi 地址」是**本地管理位 MAC**（`ba:` / `62:`），于是 **en0 在没有 IPv4 的那一刻被整块丢弃**；
   剩下有地址的只有 `bridge100` / `bridge101` / `utun19`，又都被 `identity` 的虚拟前缀过滤掉 →
   `primary_mac()` 返回 `None` → 指纹静默保留旧值。
4. 身份只在 `LanShareState::from_app` 启动那一刻算一次，运行期间网络就绪 / 换网都不会重算，
   所以化石值会跟着进程活一整天。

同时发现两个附带缺陷：

- `VIRTUAL_PREFIXES` 里写的是 `"vmnet"`，而 Apple Silicon 上 Parallels 的接口名是 **`vmenet`**（字面不匹配），
  `anpi` / `ap` / `nan` 也不在表里。今天它们排名输给 en0 所以没出事，en0 缺席时就会误选。
- 占位 MAC（后 5 字节全 0）被当作合法身份：两台同镜像的机器会撞 ID，`announce.fingerprint == self_fingerprint`
  会把对方当成"自己"直接忽略。

非目标：本次不改组播发现逻辑（客户机"能看到别人、别人看不到它"是另一条线，等现场抓包结论）；
不改设置页展示契约；不动聊天/传输协议。

## 2. 设计

### 2.1 网卡枚举：给身份一条"允许没有地址"的入口

`NetworkInfo` 增加 `current_including_addressless()`，与现有 `current()` 共用一套解析，差别只在最后一层过滤：

| 调用方 | 过滤规则 |
| --- | --- |
| `NetworkInfo::current()`（设置页 / 地址列表） | 有地址就留；没地址时只留「像物理网卡 + MAC 全局管理位」，避免虚拟口刷屏 |
| `NetworkInfo::current_including_addressless()`（身份识别） | 有地址就留；没地址时只要求「像物理网卡」（`en*` / `eth*` / `wl*`）且有 MAC |

过滤逻辑抽成纯函数 `keep_interface(has_address, name, mac, include_addressless)`，便于单测。
Windows 侧 `HardwareInterface` 已经表达"物理网卡"，`platform_interfaces` 接受同签名但忽略该开关（注释说明）。

### 2.2 身份挑选：兜底枚举 + 补全虚拟前缀 + 拒绝占位 MAC

- `primary_mac()`：先按现有列表挑；挑不到再用 `current_including_addressless()` 兜底（启动早于 Wi-Fi 拿地址时，
  en0 仍能被读到 MAC，排名 `en0` 最优先）。
- `VIRTUAL_PREFIXES` 补 `vmenet` / `anpi` / `ap` / `nan`（保留 `vmnet` 兼容）。
- `normalize_mac()`：后 5 字节全 0 的 MAC 视为占位值，返回 `None`（`02:00:00:00:00:00` 这类不再被当成身份）。

### 2.3 指纹生命周期：占位值失效 + 网络变化重算

- `LanShareSettings::ensure_fingerprint()`：指纹为空**或为占位 MAC** 时重新生成 UUID（并回写）。
- `LanShareState::refresh_identity(app)`：读 MAC → 与当前指纹比较 → 变更则回写并推快照。
  - 读不到 MAC 时 `logs::warn` 一行（含当前指纹与失败细节：读不到网卡列表 / 枚举到 N 块但无可用 MAC），
    同一次退化状态只记一条；不阻断启动、不加界面常驻文案。
- **退化态定期重试**：指纹还不是 MAC（UUID 回退态）时，发现线程每 30 秒重试一次 `refresh_identity`。
  只在换网（IPv4 集合变化）时重算不够——开机时 en0 可能已存在但没有 IP，之后也没有新增地址，
  现场就是「启动那一刻读不到，之后再也不重试」。
  - 调用点：① `start()`（`logs::init` 之后，启动即有记录）；② 发现线程检测到本机 IPv4 集合变化时
    （换网 / 开机后 Wi-Fi 才拿到地址），最多每 3 秒一次判断，只有真变化才写盘。
- 身份变化后对端会先看到一个"新设备"，但这是从占位值恢复成真实身份的必要代价；占位值本来也无法当稳定 ID。

## 3. 影响面与风险

- 改动文件：`src-tauri/src/netinfo.rs`（门面 + unix 平台文件）、`src-tauri/src/lanshare/identity.rs`、
  `src-tauri/src/lanshare/mod.rs`、`src-tauri/src/lanshare/discovery.rs`、`docs/features.md`。
- 设置页展示不变（仍走 `current()`），不会多出 `en3` / `anpi` 这类占位行。
- `refresh_identity` 在发现线程里调用，只做一次 `getifaddrs` + 一次加锁，成本与现有 3 秒地址检查同级。
- 身份变化会中断"按 fingerprint 关联的历史会话"（对方侧），因此只在**确有必要**时触发：仅在 MAC 与当前值不同时写盘；
  正常情况下同一台机器始终读到同一个 MAC，不会反复变化。

## 4. 验收

- 单测：`normalize_mac` 拒绝占位值；`keep_interface` 四种组合；`pick_primary_mac` 在 en0 无地址时仍选 en0；
  `ensure_fingerprint` 替换占位值。
- `cd src-tauri && cargo test --lib` 绿；`pnpm build` 绿。
- 重启应用后：设备 ID 仍是 `62:AA:26:D2:4C:99`（本机 en0），日志无"未读取到物理网卡 MAC"。
- 人工复核：把 `lan_share.json` 的 fingerprint 改成 `02:00:00:00:00:00` 再启动，应被替换成 en0 的 MAC。
