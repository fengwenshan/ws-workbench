# GitHub 快速访问设计：测速 + 写 hosts（2026-12-08）

## 背景与目标

当前网络环境访问 GitHub（主站 / API / raw / 头像等）很慢或超时。仓库根已有手工方案
`github-hosts-pick.sh`：对每个 GitHub 域名的候选 IP 做 TLS+HTTP 实测（带内容校验防假
OK 服务器），按成功率与握手耗时挑出最优 IP，生成 hosts 片段，手动贴进系统 hosts。

本设计把这套流程产品化进应用「系统」模块（`CleanerPanel`）新页签「GitHub」：

> 一键测速 → 展示各域名最优 IP → 一键写入系统 hosts → 随时一键移除。

已确认的决策：

- **形态**：测速 + 写 hosts（不是应用内代理，不是纯展示）。
- **候选 IP 来源**：测速时向国内公共 DoH 在线解析各域名当前真实 IP，实测筛优；
  解析失败退回内置候选列表（来自 `github-hosts.txt` 实测快照）。
- **写入时机**：仅手动应用。不驻留后台、不定时自动测速、不自动更新。
- **实现架构**：Rust 原生模块 + 新命令域，前端新页签组件。

## 非目标

- 不做应用内 HTTP 代理或 git 镜像加速。
- 不做定时自动测速 / 自动写 hosts。
- 不碰 DNS 层（VPN 的 local_dns 能力），只操作系统 hosts。

## 后端：新模块 `src-tauri/src/github/`

平台无关（只有 HTTPS 请求与字符串处理，无系统调用；写 hosts 的平台差异已封装在
`hosts/file/`，macOS/Windows 各自的实现不动），不拆平台文件。

| 文件 | 职责 |
|---|---|
| `mod.rs` | 域名表（11 个域名 + 探测路径，从脚本移植）、类型契约、测速编排 |
| `doh.rs` | DoH 解析：并发查阿里 `http(s)://223.5.5.5/resolve` 与腾讯 `https://119.29.29.29/dnsquery` 的 JSON API（用 IP 直连免引导解析），合并去重 A 记录；JSON 解析为纯逻辑可单测 |
| `probe.rs` | 用 reqwest `resolve(domain, ip)` 钉住「域名→IP」：TCP 连指定 IP，TLS SNI 仍用真域名（等价 curl `--resolve`），证书校验正常；带内容校验（`<title>GitHub` / `"current_user_url"` / 非 404，思路同脚本）；按成功率→平均耗时排序 |
| `block.rs` | hosts 标记块的生成/移除/合并：`# ===== ws-workbench: github-accel (begin) =====` … `(end)`，块内带生成时间与说明注释；纯字符串逻辑，重点单测对象 |
| `fallback.rs` | 内置兜底 IP 快照（取自 `github-hosts.txt` 2026-11-10 杭州移动线路实测结果） |

### 测速流程（`github_accel_test`）

1. 每域名并发 DoH 解析（超时 2s，阿里/腾讯任一成功即可），失败落 `fallback`。
2. 候选 IP 并发实测：连接超时 3s、单次请求总超时 8s、每 IP 2 次、限全局并发；
   内容校验失败视为失败。
3. 每域名取「成功率 → 平均握手+首字节耗时」最优前 3；全部 0 成功的域名标
   `blocked: true`（SNI 疑似封锁，放入 hosts 无害但不生效）。
4. 所有域名全 0 成功 → 返回结构里整体标记网络不可用，前端禁用「应用」。

### DoH 细节

- 阿里：`GET http://223.5.5.5/resolve?name=<domain>&type=1`（明文 HTTP，但目标域名
  只是拿候选 IP，后续仍有 TLS 内容校验兜底，不怕污染返回假 IP——假 IP 过不了内容校验）。
- 腾讯：`GET https://119.29.29.29/dnsquery?name=<domain>&type=1`（DoH JSON，证书是
  `dns.pub`，需 `danger_accept_invalid_certs`？**否**——该客户端只发 DoH 请求，证书
  校验失败就跳过该源，还有阿里与兜底可用，不开危险开关）。
  实测若腾讯证书校验不可用，仅保留阿里 + 兜底，不影响功能。
- 两源结果合并去重，数量截断（每域名最多 6 个候选）。

## 命令域 `commands/github.rs`（4 个无状态命令）

- `github_accel_status` — 读系统 hosts，解析是否已有加速块，返回
  `{ active, generated_at, entry_count, domains }`。
- `github_accel_test` — 执行测速，返回每域名 top IP 与耗时；不写任何东西。
- `github_accel_apply` — 入参 `[{ domain, ips }]`（前端从测速结果选定，最多 3 个/域）；
  后端 `hosts::read_hosts` → `block::remove`（容错：无块时原样）→ `block::append` →
  `hosts::validate_content` → `store::create_backup` → `hosts::write_hosts`（提权 +
  刷新 DNS），返回与 `HostsSaveResult` 同构的结果（saved/path/backup_id/…）。
- `github_accel_remove` — 读 hosts → 移除块 → 校验 → 备份 → 写回。

无后端常驻状态，不新增事件（第 10 条判断标准：一次性动作走 command）。
不新增持久化数据：状态就是系统 hosts 本身；测速结果是前端临时状态；
`config.json` 不加字段，加密规则不触发。

## 前端

- `src/api/github.ts` — 四个命令的类型化封装（组件不直接 invoke，第 10 条）。
- `src/components/github/GithubPanel.vue` — 挂进 `CleanerPanel` 页签
  `github`，懒加载模式同 `HostsEditor`（`v-if="visited.has('github')"`）。
- 交互：
  - 进页签先查 `github_accel_status`，已加速则显示当前条目数与生成时间。
  - 「开始测速」主按钮；测速中禁用并可取消（丢弃过期结果，revision 模式）。
  - 结果表：域名 / 选中 IP（等宽 `.mono`）/ 成功率 / 耗时；SNI 封锁行用中性色 tag。
  - 测速完成后「应用到 hosts」升为主按钮（同一时刻只有一个 primary，第 10 条）。
  - 「移除加速」Popconfirm 确认（危险操作白底红字）。
  - 应用成功给一条可关闭 Alert：「浏览器如仍慢，重启浏览器清其内部 DNS 缓存」——
    仅操作后出现，不做常驻小字（第 10 条）。
- 样式只用 `main.css` 令牌，px 偶数，圆角 4/6/12，亮暗主题都自检。

## 错误处理

- DoH 失败：静默落兜底，结果条目标注来源（`doh` / `fallback`）。
- 全部 IP 失败：禁用「应用」并说明疑似 SNI 封锁 / 网络不通。
- 写 hosts 失败：复用 `hosts::write_hosts` 链路的错误信息（含提权取消）原样展示。
- 提权取消（用户点了取消）：不算错误弹窗，提示「已取消」，不写日志报错。

## 测试与验收

- 单测（`#[cfg(test)]`，不依赖真实网络）：
  - `block.rs`：生成/移除/合并——无块、已有旧块、空 hosts、标记残缺容错、
    块内含用户同名标记（不可能，标记串固定）；
  - `doh.rs`：JSON 样例解析（阿里/腾讯两种应答格式）、去重、截断；
  - `probe.rs`：排序比较函数、内容校验规则表；
  - `mod.rs`：域名表完整性（每域名有探测路径）。
- `pnpm build` + `cd src-tauri && cargo test --lib` 绿。
- 手工（macOS 实机）：测速 → 应用 → `curl --resolve` 或浏览器验证生效 → 移除 →
  确认 hosts 还原。重启应用按第 1 节流程。
- Windows：github 模块平台无关无需 TODO；整链路（RunAs 弹窗 + flushdns）依赖现有
  Hosts 模块行为，按下述步骤人工验收后删除本 TODO：
  `TODO(platform-verify:windows)`: GitHub 加速整链路——「系统 → GitHub 加速」点开始测速
  （预期 12 个域名出结果或标封锁）→ 应用到 hosts（预期一次 UAC，确认后
  `type C:\Windows\System32\drivers\etc\hosts` 能看到 begin/end 标记块）→
  浏览器打开 github.com 验证变快 → 移除加速（预期再次 UAC 且块被删除）；
  验证步骤：同上四步；期望：块内条目生效、块外内容不变、取消 UAC 时报错不写坏文件；
  不可在无 UAC 的 CI 环境验证。
- 收尾：`github-hosts-pick.sh` / `github-hosts.txt` 从仓库根删除（能力已进应用，
  方法论要点已移植进代码注释与本设计），避免两份漂移。

## 文档同步

- `docs/features.md`：新增「GitHub 加速」小节（功能语义、入口、依赖链路）。
- `README.md`：文档索引无需改动（features.md 已在索引中）。
- 本设计文档按实际实现修订（如 DoH 源可用性）。
