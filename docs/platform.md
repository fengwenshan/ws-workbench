# 平台与限制

> 来源：原 [README](../README.md) 的「平台与限制」章节；平台代码规则见 [AGENTS.md](../AGENTS.md) 第 7 节。

| 项 | Windows | macOS |
| --- | --- | --- |
| VPN 提权 | 计划任务免 UAC，失败回退 UAC 弹窗 | 系统授权框 |
| 虚拟网卡 | Wintun 驱动 | 系统 utun |
| 分流实现 | 路由注入：NRPT 按域名解析 + 隧道路由（不抓包） | 路由注入：`/etc/resolver` + 本机转发器 + 隧道路由（不抓包） |
| 按域名解析 | NRPT（`Add-DnsClientNrptRule`）指向 VPN DNS，**不用本机转发器、不占 53** | `/etc/resolver` + 本机转发器（`127.0.0.1` 随机高位端口 + `port` 字段，不占 53） |
| 路由查询 | PowerShell JSON（`Get-NetRoute` 等） | `route` / `ifconfig` / `netstat` |

其余已知限制：

- 打包只支持 Layui 项目
- macOS 最低系统版本 11.0：内置 openconnect 是 arm64 + x86_64 的静态产物（`minos 11.0`），`tauri.macos.conf.json` 把 `LSMinimumSystemVersion` 固定为 11.0；10.13–10.15 的旧机器不再支持
- 相对路径含空格的文件会被跳过
- 分流只处理 IPv4：域名解析可能返回 AAAA，IPv6 目标不进隧道、仍走系统默认路由
- 域名分流只覆盖系统解析器（getaddrinfo）：自带 DoH/DoT 的应用不受控
- Windows 上按域名解析直接走 NRPT：Windows DNS Client 不会把指向回环地址的 NRPT 查询送出来（`127.0.0.1` / `127.0.0.2` 实机各试一次，探针 2.5 秒零查询），所以本机转发器在 Windows 上不启用、也不占 53；子域路由靠扫系统 DNS 缓存 + 每 15 秒主动解析补齐。布线顺序是「装 NRPT → 先读系统 DNS 缓存 → 再清缓存 → 拿读到的地址当解析线程的第 0 轮」：反过来做，flush 会把「连接前用户已经打开过的内网域名」一起抹掉，而 Windows 没有本机转发器，这份缓存是首批 `/32` 的唯一来源（现场表现就是「通知说连上了，内网还要再等七八秒」）。读缓存现在走 `dnsapi.dll` 的 `DnsQuery_W` + `DNS_QUERY_NO_WIRE_QUERY`（只用本地缓存、不发查询）：按 `dns-subs.txt` 里的已知子域和规则域名逐个直查，毫秒级；原来那次 `Get-DnsClientCache` 全表导出是 1 秒。第 1 轮补扫（后台那条 PowerShell 全表扫描）不再挡住通知，最多等 600 毫秒就先置就绪。首轮跑完即 `VpnStatus::ready`，系统通知绑在它后面。macOS 的 `/etc/resolver` 支持 `port`，转发器绑随机高位端口，53 留给 Clash / dnsmasq。服务端下发的内网范围（默认域名 / split-include）只展示、不参与分流，所以不会再有「服务端一推就接管」的隐式路由；第三方程序自己解析出来的地址仍由缓存扫描兜住：刚连接的一分钟每 1 秒扫一次（首次访问新子域最密集的时段），之后回到每 3 秒；扫到的子域名记进会话目录的 `dns-subs.txt`（上限 64），连接时先主动解析一遍，常用的内网地址首批就进隧道，不用等用户点开页面才补路由；已装 `/32` 的复检改成每 15 秒一次（不再每轮重装一遍 PowerShell）
- **连接前的网络快照走 Win32**：网卡 / 默认路由 / 接口跃点三张表用 `GetAdaptersAddresses`（带 `GAA_FLAG_INCLUDE_PREFIX`，前缀长度取 `OnLinkPrefixLength`）、`GetIpForwardTable2`（`PrefixLength == 0` 即默认路由）、`GetIpInterfaceTable` 直接读，三次只读调用不需要管理员权限，实机 9 毫秒；同一个脚本走 PowerShell 是 2.4 秒（用户机 2.9 秒），全压在「点连接到能用」的路上。取不到网卡列表（老系统 / 调用失败）时自动退回原来的单脚本路径，行为与以前一致。
- **隧道路由下发走 Win32**：`GetIpForwardTable2` 读一次表判断哪条还没有，缺的用 `CreateIpForwardEntry2` 补（`NextHop 0.0.0.0` = on-link，`Metric` 1，只写 ActiveStore），整批毫秒级；原来是 `Get-NetRoute` + `New-NetRoute` 拼成的 PowerShell，实机 2 秒。worker 是提权进程，写路由本来就有权限；任何一条失败就整批退回原来的脚本路径（脚本幂等，重复下发无害），日志里留一行「原生下发 … 失败：…；退回 PowerShell 脚本」。断开时仍然用一次 PowerShell 批量删（`teardown_routes_script`），没有改动。
- **布线只剩一次进程启动**：写 NRPT、读回规则、清空缓存合在**一个** PowerShell 脚本里（缓存读取已经挪到 Rust 里按名字直查，见下一条）；worker 启动阶段那次「清理残留 NRPT」已去掉——有域名规则时写 NRPT 的脚本第一句就是删同前缀旧规则，没有域名规则时布线里会再清一次。连接前清理「VPN 服务器主机路由」也换成了 Win32（`GetIpForwardTable2` + `DeleteIpForwardEntry2`，失败退回原来的脚本），原来是 0.8 秒的 PowerShell。
- **隧道接口由 worker 直接配（`vpn/tunnelcfg/`）**：vpnc 脚本只把 `ip4 / mask / mtu / tunidx / vpngw` 回报出来就退出，地址（`CreateUnicastIpAddressEntry`）、MTU（`SetIpInterfaceEntry`）、到 VPN 服务器的防环主机路由（`CreateIpForwardEntry2`）由 worker 在收到 `done=connect` 时用 Win32 下发，毫秒级；配完回读 `GetUnicastIpAddressTable` 校验，没配上就退回脚本当初那三条命令行（`netsh` 两次 + `route`）。脚本里这三条命令实机 0.83 秒。macOS 侧保持原样：vpnc shell 脚本里的 `ifconfig` 本来就是毫秒级，`tunnelcfg/macos.rs` 是空实现。
- 系统代理（Clash / Surge / 公司代理）开着且规则域名不在绕过列表里时，浏览器会把域名交给代理自己解析，按域名分流对它不起作用；连接后会在代理页顶部提示一句「设置相应的规则绕过代理即可」并写进 worker 日志（缺失域名只在日志里列出），把 `*.域名` 加进代理绕过（或停用系统代理）再重连即可。macOS 的随机端口转发器写法仍需真机验收，见 `src-tauri/src/vpn/local_dns/macos.rs` 的 `TODO(platform-verify:macos)`
- 规则与代理模式的改动都会热生效（worker 轮询 `rules.json` / `mode` 后重新布线），不需要断开重连
- 系统清理的 Windows 运行时行为已补实机冒烟：注册表三视图枚举、MSI/exe 卸载退出码映射、残留扫描与回收站删除、硬拒名单与 HKCU 键删除都有对应用例（`src-tauri/src/cleaner/windows_smoke.rs`，与 `macos_smoke.rs` 对称），2026-11-13 在 Windows 11 全绿；用法见下面「实机冒烟」。仍需人工验收的只剩需要点 UAC 的路径（提权批量删除、HKLM 键删除）与真实 MSI 应用卸载，按项目规则保留 `TODO(platform-verify:windows)` 并写明了验证步骤；安装包的 NSIS 卸载钩子已实现并通过 `makensis` 编译检查（含新的 PowerShell 三类勾选界面），进程未退出则中止、勾选删除/保留数据、自定义附件目录提示仍需在 Windows 实机走一遍（计划见 `docs/superpowers/plans/2026-11-10-installer-uninstall.md` 的 Phase W）
- `~/.Trash` 内容受 TCC 保护，删除结果以「原路径消失 + trash API 成功」为准
- 卸载残留只做精确匹配（bundle id / 注册表键 / 精确应用名），存在非标准目录的数据需要手动清理
- 托盘快捷面板的原生弹出（真实点菜单栏图标）受 macOS 辅助功能/屏幕录制权限限制，自动化测试只覆盖了页面渲染、位置计算与 `cargo check`，首次使用请手动点一下确认弹窗位置与失焦收起
- 快捷面板的透明圆角窗口在 macOS 上依赖 `macos-private-api`，因此不支持 Mac App Store 渠道
- 剪贴板历史在 macOS / Windows 启用（Linux 不启用）；历史加密落 SQLite、图片附件单独密文存放，**不联网**；默认快捷键在应用运行期间全局生效，会占用其它 app 的同款组合，可在「系统 → 剪贴板」齿轮里改。富文本回贴是尽力而为：依赖 source app 是否写入 HTML、目标 app 是否接受 HTML，图片过多或过大时可能降级成纯文本
- 局域网分享只做 IPv4、只在本应用之间互通（自定义协议，不与官方 LocalSend 兼容），传输明文、无配对密码；发现端口固定 UDP 53417（刻意避开 LocalSend 的 53317）并开了端口复用（`SO_REUSEADDR` + `SO_REUSEPORT`），传输端口也固定 TCP 53417、占用即启动失败不回退，因此同机只能跑一个实例（先退出旧版再开新版）；端口不同的新旧版本之间互不可见，升级需同步
- 多虚拟网卡 / VPN 隧道（Parallels、VMware、utun）环境下组播可能整段失效：`169.254.x` 链路本地地址不参与组播收发，发送固定保留一个默认路由出口兜底，另有每 10 秒一次的本机 /24 子网 TCP `/info` 扫描兜底发现；症状来自 macOS 现场（2026-12-04），Windows 侧同类环境（Hyper-V / WSL 虚拟交换机 + VPN）尚未实机验收，代码里留了 `TODO(platform-verify:windows)`
- Hosts 在线编辑需要管理员授权；Windows 的提权写入 / UAC 取消 / DNS flush 只做了代码审查，需实机验收；非 UTF-8 的 hosts 文件会被拒绝编辑；没有语法校验，写错条目需自己负责（可随时从备份还原）
- 更新包的断点续传只在「同版本 + 同下载 URL」内有效；服务端不支持 Range 时会退化为整包重下，系统清掉应用缓存目录后重试也会从 0 开始。Windows 上的「下载 → 退出 → 安装 → 重启」全链路只做了代码审查，需实机验收
- 浏览器插件的 360 安全浏览器 / Edge 分支：可执行文件与 profile 路径已在 Windows 实机核对（`C:\app\360\360se6\Application\360se.exe`、安装目录下的 `User Data`），但「打开各自的扩展页（`se://extensions/` / `edge://extensions/`）」和「加载已解压后 2 秒内卡片变已安装」还要人工走一遍，见 `src-tauri/src/browser_ext/windows.rs` 的 `TODO(platform-verify:windows)`；默认浏览器已从 `UrlAssociations` 的 `UserChoice` ProgId 反查 open command 映射到 `is_default`（2026-12-08 实机验证，Chrome 正确标记），「默认浏览器」登录不再依赖 ticket 兜底
- Windows 上 Chrome 的**未打包扩展 ID 按目录路径的 UTF-16LE 字节**做 SHA-256（macOS 是 UTF-8），算错会让 `chrome-extension://<id>/tabs/bridge.html` 直接 404、cookie 桥 8 秒超时。2026-12-09 实机核对：本机 Chrome `Secure Preferences` 里 2 条 `location=4` 记录的 ID 与 `oa::id` 算出的完全一致；真实 bridge + Chrome 打开扩展页能收到 `/cookies`、`/done`（`cargo test --lib -- --ignored oa::bridge` 的实机冒烟）
- 低完整性（沙箱 / 受限令牌）进程拉起 `chrome.exe` 时，UIPI 不把 URL 交给已运行的 Chrome，页面根本不会打开——表现为「一个请求都没到 bridge」。开发/调试 cookie 桥必须用中完整性会话，否则会误判成插件或 ID 的问题
