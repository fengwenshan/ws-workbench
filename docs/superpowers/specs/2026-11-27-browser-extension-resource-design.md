# Risen OA 浏览器插件资源卡设计

日期：2026-11-27
更新：2026-12-02（补浏览器探测、选择器、加载检测）
状态：待实现
关联：`docs/superpowers/plans/2026-12-02-browser-extension-resource.md`

## 1. 背景与问题

「设置 → 资源」目前只有 DeepSeek 工作区插件一条真实资源，`Chrome 插件` 是占位行
（`available=false`，note「Chrome 插件管理规划中」，见 `commands/resources.rs` 的
`chrome_placeholder`）。员工用的 Risen OA 依赖浏览器插件 `risen-oa-chrome`，发布包在
Gitee `feng_wenshan/risen-oa-chrome` 的 `dist` 分支（`build-info.txt` +
`risen-oa-chrome.zip`，MV3），但现在只能自己找包、解压、加载。

浏览器侧的限制决定了方案边界：

- Chrome 73 起禁止安装非商店来源的 CRX，开发者模式也不放行；只剩「加载已解压的扩展程序」
  与企业策略（`ExtensionInstallForcelist` + 自托管 `update.xml`）两条路。
- Chrome 137 起移除了 `--load-extension`，本机 Chrome 158 上带这个参数也不会加载。
- 直接改 Chrome 的 profile 注入扩展属于修改用户浏览器配置，Chrome 会校验 / 回写，可能
  损坏配置，不做。
- 360 安全浏览器 / 360 极速浏览器是 Chromium 分支，扩展管理页提供「加载已解压的扩展程序」；
  没有上架商店，也不该让员工自己找包。
- 解压目录加载的扩展不会自动更新；换版本后必须由用户在扩展页点一次「重新加载」。

实测结论（本机 Chrome 158，临时 profile + `Extensions.loadUnpacked`）：解压加载的扩展
记录在 `<profile>/Secure Preferences` 的 `extensions.settings.<id>`，
`location = 4`、`path` 是**规范化后的绝对路径**（`/tmp/x` 记成 `/private/tmp/x`）、
`disable_reasons = []`。这为「确认加载成功」提供了只读依据。

## 2. 目标 / 非目标

目标：

- 探测本机可用的浏览器（本期只认 Chrome），卡片只在检测到浏览器时出现；没检测到就整卡不显示。
- 点「安装」时按用户要求选择浏览器：检测到多个才让选，只有一个直接装。
- 下载 zip、解压到固定托管目录，弹窗给出扩展页 / 目录与步骤，不自动打开浏览器或目录。
- 轮询浏览器配置，确认扩展真的加载后提示「已安装到 Google Chrome」，卡片状态变「已安装」。
- 检测更新与 DeepSeek 插件一致：进设置页检查、5 分钟缓存、顶部「重新检测」强制刷新、
  行内展示失败原因。
- 不需要管理员权限，不改浏览器配置 / 策略，不依赖浏览器登录或应用商店。

非目标：

- 不做 CRX 打包，不做 Chrome / 360 企业策略静默安装。
- 不做后台轮询，也不发系统通知提示更新（本期只在设置页检查）。
- 不改 `risen-oa-chrome` 扩展本身（本仓只有发布包，源码不在本仓库）。
- 本期不实现 360 安全 / 极速浏览器（Windows 实机与加载方式未验证），下一期单独做；
  代码结构按多浏览器设计，不写死 Chrome。
- 不管理其它浏览器扩展。

## 3. 术语

| 术语 | 含义 |
| --- | --- |
| 资源 | ws-workbench 可下载 / 安装的附加组件，本期两条：DeepSeek 工作区插件、Risen OA 浏览器插件 |
| 浏览器探测 | 按平台标准安装位置找浏览器可执行文件；找不到的不进列表 |
| 托管目录 | `<data_dir>/browser-extensions/risen-oa-chrome`，解压后的扩展文件；浏览器加载的就是这个目录 |
| 本地版本 | 托管目录 `manifest.json` 的 `version` |
| 最新版本 | Gitee `dist/build-info.txt` 的 `version` |
| 加载 | 用户在浏览器扩展页「加载已解压的扩展程序」指向托管目录；应用无法代劳 |
| 已安装 | 轮询浏览器配置确认该托管目录已被浏览器加载（`location = 4`），不是「文件已下载」 |

## 4. 方案选择

| 方案 | 做法 | 结论 |
| --- | --- | --- |
| A 托管解压 + 引导加载 | 下载 zip 解压到固定托管目录；探测浏览器、选择目标；弹窗给出扩展页 / 目录；轮询确认加载 | **采用** |
| B 只下载 zip | 下载到「下载」目录并打开 Gitee | 放弃：路径漂移、浏览器记不住目录、更新不可控 |
| C 写浏览器 profile / 策略 | 改 Chrome/360 的 Preferences / Secure Preferences 或写 `ExtensionInstallForcelist` | 放弃：profile 是受保护的不稳定格式，macOS 要管理员 / 托管配置，360 是否认 Chrome 策略未验证；失败会损坏用户浏览器配置 |

方案 A 的取舍：把「下载 / 版本 / 更新 / 确认」收进应用，把「浏览器里那一下」留给用户；
固定托管目录让浏览器记住路径，「重新加载」是解压加载唯一可行的更新生效方式。

## 5. 远端契约

- 仓库：`feng_wenshan/risen-oa-chrome`（Gitee），分支 `dist`。
- 版本清单：`https://gitee.com/feng_wenshan/risen-oa-chrome/raw/dist/build-info.txt`

```text
commit:   e71ceddb476b845ddc2d721edd321c8dab438b75
branch:   main
version:  0.0.1
built_at: 2026-11-27T06:18:17Z
sha256:   9da952b04152d4677778c295d354fdced9c3463295975a3a9535ffcfad7df102
```

  解析规则：逐行 `key: value`，两侧去空白；`version` 必填，缺失或为空 → 检查失败。

- 下载：`https://gitee.com/feng_wenshan/risen-oa-chrome/raw/dist/risen-oa-chrome.zip`
  （固定文件名，不按版本命名）。
- 只走 Gitee：GitHub 上没有对应公开仓库，不编造兜底源。
- 不校验 `build-info.txt` 里的 `sha256`：它和 zip 来自同一个响应，只能发现传输损坏，
  而 zip 自带 CRC 已在解压时校验，manifest 版本也会与清单比对；为此引入 `sha2` 依赖不划算。
- 排障 / 测试覆盖：`WS_EXT_GITEE_WEB`（默认 `https://gitee.com`）、`WS_EXT_GITEE_REPO`、
  `WS_EXT_GITEE_BRANCH`。
- 缓存：查询结果内存缓存 5 分钟；`force=true` 忽略缓存。
- 网络：系统 `curl`。清单 `-sSfL --max-time 8`；插件包
  `-sSfL --max-time 120 --max-filesize 67108864`。失败时把 curl stderr 摘要带进错误文本。

## 6. 本地布局与生命周期

```text
<data_dir>/browser-extensions/
  risen-oa-chrome/                        # 托管目录：manifest.json + 扩展文件
  .staging-risen-oa-chrome-<pid>-<ts>/    # 安装临时目录，成功后改名为托管目录
  .old-risen-oa-chrome-<pid>-<ts>/        # 更新时的旧版本，成功后删除
```

- `data_dir` 走 `config::data_dir(app)`，复用 app_data_dir → app_config_dir → 用户目录回退链。
- 扩展文件必须是明文，浏览器才能加载。它是第三方发布产物，不是用户数据，因此不套用
  `crypto::encrypt_str` / WST1；代码注释与本文档都写明，避免评审误判。
- 安装 / 更新：
  1. 解压到 staging；
  2. 校验 manifest 与版本；
  3. 旧托管目录改名为 old（没有就跳过）；
  4. staging 改名为托管目录；
  5. 删除 old。
  任一步失败都回滚：old 改回托管目录，staging 删除，旧版本保持可用。
- 卸载：删除托管目录，并清理该资源遗留的 staging / old（上次崩溃残留）。确认框要求先在
  浏览器扩展页移除；否则浏览器里会留下指向已删除目录的损坏条目。
- 旧占位行 `chrome-extensions` 删除；无持久化数据，不需要迁移。

## 7. 后端设计

### 7.1 模块边界

- `src-tauri/src/software/`：`browsers()` 统一探测 Chrome / Edge / Safari / Firefox / Arc / Brave
  与图标；macOS / Windows 各自实现。
- `src-tauri/src/browser_ext/mod.rs`：门面，按平台再导出，只做分发；浏览器列表来自 `software::browsers()`。
- `src-tauri/src/browser_ext/common.rs`：`BrowserInfo`、build-info 解析、远端查询 / 下载、
  zip 校验解压、目录布局、本地状态、图标读取、加载检测（给定 profile 根目录）、浏览器探测缓存；
  不出现 `target_os` 分支。
- `src-tauri/src/browser_ext/macos.rs` / `windows.rs`：Chrome 安装位置探测、打开
  `chrome://extensions`、Chrome profile 根目录；两份互不引用。
- 命令仍归 `src-tauri/src/commands/resources.rs`，只做参数校验、`spawn_blocking`、
  `ResourceStatus` 映射。
- 非 macOS / Windows 目标 `compile_error!`。

### 7.2 浏览器探测

```rust
#[derive(Clone, Serialize)]
pub struct BrowserInfo {
    pub id: String,          // 本期只有 "chrome"
    pub name: String,        // "Google Chrome"
    pub icon: Option<String>,// data:image/png;base64,...；取不到为 None
    #[serde(skip)]
    pub program: PathBuf,    // 可执行文件 / .app 路径
}
```

- macOS：`/Applications/Google Chrome.app`、`~/Applications/Google Chrome.app`，
  可执行文件 `Contents/MacOS/Google Chrome`；图标复用 `openwith::mac_icon`（sips → 64px PNG）。
- Windows：`%ProgramFiles%`、`%ProgramFiles(x86)%`、`%LOCALAPPDATA%` 下的
  `Google\Chrome\Application\chrome.exe`；图标复用 `openwith::windows_icons`。
- 探测结果进程内缓存；`force=true`（资源「重新检测」）重新扫。
- 探测列表现在覆盖 Chrome / Edge / Safari / Firefox / Arc / Brave（登录页共用），
  但 `BrowserInfo.supports_extensions` 目前只有 Chrome 为 true；扩展卡与安装命令都按这个字段过滤，
  Safari / Firefox 不会出现在「安装到浏览器」里。
- `id` 稳定，后续加 360 时只追加 `"360se"` / `"360chrome"`，前端按 `id` 取引导文案。
- 一个都没探测到：`resource_list` 不返回该资源行，界面整卡隐藏。
- 隐藏插件：本机没有 server 为 `vpn.risencn.com:1218` 的 VPN 配置、且插件未下载时，前端不渲染该行
  （`oaVpnConfigured` 由 `config.vpn_profiles` 推导，`installed` 由资源状态给出）。
  已下载 / 已安装过的插件即使删掉 VPN 配置也保留卡片（方便更新 / 卸载）；卸载后且没有这份配置才隐藏。
  添加配置后立即出现，VPN 连接状态不影响。后端仍会返回该行，隐藏只是界面层，不影响直接调用安装命令。

### 7.3 数据模型

`ResourceStatus` 新增：

```rust
pub install_path: Option<String>, // 托管目录；DSH 资源为 None
pub icon: Option<String>,         // 扩展包图标；DSH 资源仍由前端取应用图标
pub loaded_in: Vec<String>,       // 已确认加载的浏览器 id；未下载 / 未加载为空
```

`browser_ext` 内部：

```rust
pub struct ExtensionStatus {
    pub installed: bool,              // 托管目录有效（已下载）
    pub loaded_in: Vec<String>,
    pub installed_version: Option<String>,
    pub latest_version: Option<String>,
    pub update_available: bool,
    pub error: Option<String>,
    pub install_path: String,
    pub icon: Option<String>,
}
```

行内容：id `risen-oa-chrome`，kind `chrome-extension`，名称「Risen OA 浏览器插件」，
描述「用于 Risen OA，在 Chrome 扩展页加载后生效」。

### 7.4 命令

| 命令 | 变化 | 说明 |
| --- | --- | --- |
| `list_browsers(force)` | 新增 | 返回探测到的浏览器（含图标）；前端选择器与状态文案用 |
| `browser_extension_install(app, browser_id)` | 新增 | 确保包是最新 → 返回浏览器、路径、最新状态；不自动打开浏览器或目录 |
| `browser_extension_loaded(browser_id)` | 新增 | 只读扫描 Chrome / Edge profile，确认托管目录已加载 |
| `browser_extension_update(app)` | 新增 | 只更新包（下载 + 换目录），不打开浏览器；更新后由用户点「重新加载」 |
| `resource_list(app, force)` | 签名加 `app` | 没探测到浏览器时省略扩展行；扩展行带 `loaded_in` |
| `resource_uninstall(app, id)` | 签名加 `app` | 扩展：删托管目录 |
| `resource_install` | 不变 | 仅 DeepSeek；扩展安装走 `browser_extension_install` |
| `open_dir(path)` | 复用 | 「打开插件目录」直接调现有命令 |

`browser_extension_install` 返回：

```rust
pub struct BrowserInstallResult {
    pub browser: BrowserInfo,
    pub install_path: String,
    pub status: ResourceStatus,
}
```

安装只负责把包准备好并返回路径；浏览器和目录都不自动打开，由前端引导弹窗里的
[打开插件目录] / [打开扩展页] 手动触发。

### 7.5 下载与校验

1. 取最新版本（缓存或强制刷新），下载 zip 到内存（1.1 MB 量级）。不落临时文件：
   Windows `%TEMP%` 可能不可写，`curl -o` 会以退出码 23 失败，而网络其实是通的。
2. 解压前校验 zip 条目：
   - 必须是相对路径、使用 `/`；拒绝绝对路径、含 `:`、含 `\`、含 `..` / `.` 段、空名。
   - 拒绝符号链接（unix mode 的 `S_IFLNK`）。
   - 最多 512 个文件、解压总量最多 64 MiB、单文件最多 32 MiB。
3. 解压到 staging 后读取根级 `manifest.json`：
   - `manifest_version == 3`；`name`、`version` 非空。
   - `version` 必须等于第 1 步的远端版本，否则报「下载到的版本与远端最新不一致，请重试」
     并清理 staging（防清单与包不同步）。
4. 图标：按 `manifest.icons` 取最大尺寸（128 → 48 → 16），只允许托管目录内的相对路径，
   读成 PNG data URL；失败不影响安装。

### 7.6 安装结果

- 已下载且版本等于最新：跳过下载，直接返回状态。
- 已下载但落后：按 §6 换目录后返回状态。
- 不自动打开浏览器，也不自动打开 Finder / 资源管理器：安装成功后前端直接弹出引导弹窗，
  由用户点 [打开插件目录] / [打开扩展页] 触发（命令见 §7.4）。
- 引导弹窗里的 [打开扩展页] 仍按平台打开扩展管理页；失败在弹窗里提示。
- macOS 不能把 `chrome://extensions` / `edge://extensions/` 直接交给浏览器命令行：已开的 Chromium
  只会激活窗口，不导航。实现改为 `/usr/bin/osascript` 执行 AppleScript：activate 对应浏览器，
  没有窗口就新建，`make new tab at end of tabs of window 1 with properties {URL:"..."}`，再把新标签
  设为 active；Chrome 用 `Google Chrome` + `chrome://extensions`，Edge 用 `Microsoft Edge` +
  `edge://extensions`。首次使用需要用户在系统设置 → 隐私与安全性 → 自动化里允许 ws-workbench
  控制浏览器；`src-tauri/Info.plist` 已声明 `NSAppleEventsUsageDescription`。不关闭用户已有窗口。
- Windows 不能把 `chrome://extensions` / `edge://extensions/` 直接交给浏览器命令行：Chromium 会拦截
  外部来源的内部 URL，已开实例只得到一个「新标签页」。Windows 实现改为先聚焦对应浏览器窗口，再用
  UI Automation 把地址写进 omnibox 并回车；360 安全浏览器不暴露 UIA 编辑框，退回 `Ctrl+L` +
  剪贴板粘贴（绕过中文输入法）+ 回车。不自动改浏览器设置，也不关闭用户已有窗口。
- 这段脚本含 C# here-string 与引号，必须用 PowerShell `-EncodedCommand` 执行；`-Command` 会吞掉双引号，
  `@"` 变成 `@` 后整段语法错误。

### 7.7 加载检测

只读扫描 Chrome / Edge profile，判断托管目录是否已被加载：

- profile 根目录：macOS Chrome `~/Library/Application Support/Google/Chrome`、
  Edge `~/Library/Application Support/Microsoft Edge`；Windows Chrome
  `%LOCALAPPDATA%\Google\Chrome\User Data`、Edge `%LOCALAPPDATA%\Microsoft\Edge\User Data`。
- 遍历根目录下含 `Preferences` / `Secure Preferences` 的子目录（`Default`、`Profile *`、
  `Guest Profile` 等），两个文件都看。
- 解析 JSON，遍历 `extensions.settings.*`：
  - `path` 与托管目录比较前先规范化（`fs::canonicalize`，解掉 `/tmp → /private/tmp` 这类符号链接）；
  - `location == 4`（解压加载）；
  - `disable_reasons` 缺失或为空；
  - Windows 路径按大小写不敏感比较（由平台传入标志，`common` 里不写 `cfg`）。
- 命中即视为已加载；读不到 / JSON 损坏 / 没有扩展 → false，不报错。
- 只读，不写 profile；不根据 `Secure Preferences` 的 MAC 做任何校验。

实测样本（Chrome 158）：

```json
"extensions": { "settings": { "<id>": {
  "path": "/private/tmp/ws-ext", "location": 4, "disable_reasons": []
} } }
```

### 7.8 状态与更新检测

- `installed` = 托管目录存在且 `manifest.json` 可解析（只代表已下载）。
- `loaded_in` = 已加载的浏览器 id；未下载时恒为空。
- `update_available` = 远端版本 > 本地版本（数字段比较，复用 `version_segments` /
  `version_newer`），远端回退不提示。
- `error` = 远端检查失败原因；检查失败不清空本地已下载状态，旧包仍可加载。
- `note`：已加载时不写常驻说明，前端用 `loaded_in` + 浏览器名在卡片底部显示
  「已在 Google Chrome 启用」（成功色）；有更新时后端写「更新后请在浏览器扩展页点「重新加载」生效」。

## 8. 前端设计

### 8.1 卡片与隐藏

- 后端没探测到浏览器时不返回该行；前端按 `kind` 渲染，不做额外平台判断。
- 名称「Risen OA 浏览器插件」，描述「用于 Risen OA，在 Chrome 扩展页加载后生效」。
- 状态文案（仅 `chrome-extension`）：
  - 检查失败 → 检查失败；有更新 → 有更新；`loaded_in` 非空 → 已安装；已下载 → 已下载；否则未安装。
- 版本行：`本地 0.0.1 · 最新 0.0.1`，有更新时 `本地 0.0.1 → 最新 0.0.2`。
- 图标：装好后用包里的图标（后端 `icon`）；未装时显示「OA」字母块，CSS 类
  `res-icon-chrome-extension`。

### 8.2 安装与浏览器选择

点击「安装」/「安装到浏览器」：

1. 目标 = 已探测、且不在 `loaded_in` 里的浏览器。
2. 目标为 0：提示「已在所有检测到的浏览器中安装」，不重复下载。
3. 目标为 1：直接调用 `browser_extension_install(id)`。
4. 目标 > 1：主按钮挂 antd `Dropdown`，菜单项带浏览器图标与名称，点哪个装哪个
   （与「打开方式」菜单的探测 / 只显示已安装应用一致）。
5. 安装返回后：刷新资源列表 → 打开引导弹窗 → 开始轮询
   `browser_extension_loaded(browser_id)`（每 2 秒，最多 3 分钟）。
6. 检测到加载：`message.success('已安装到 Google Chrome')`，关闭弹窗，刷新列表，
   卡片变「已安装」。超时或关闭弹窗：停止轮询，卡片保持「已下载」。

### 8.3 引导弹窗

新组件 `src/components/settings/ChromeExtensionGuide.vue`，antd `Modal`：

- 标题：`在 <浏览器名> 中安装`。
- 步骤（以 Chrome 为例；按 `browser.id` 取文案，后续 360 只加分支）：
  1. 打开扩展管理页（已尝试为你打开 `chrome://extensions`；没开就手动打开）。
  2. 打开右上角「开发者模式」。
  3. 点「加载已解压的扩展程序」，选择下面的目录。
  4. 首次会提示「开发者模式扩展程序」，点「保留」。
- 目录行：`.mono` 显示 `install_path`，右侧 [复制路径]。
- 底部：[打开插件目录]（`openDir`）、[打开扩展页]（`openChromeExtensions` 或复用
  `browser_extension_install` 的打开动作）、状态区（`等待检测到插件加载…` / `已加载`）。
- 打开失败时在弹窗里提示原因，不挡步骤。
- 已下载状态下可随时从卡片重开本弹窗。

### 8.4 更新

- 进入设置页 `load(false)` 静默检查（5 分钟缓存）；顶部「重新检测」= `load(true)`。
- 有更新：徽标「有更新」，出现 [更新]；点更新调用 `browser_extension_update`，
  成功后提示「已更新到 vX，请在浏览器扩展页点「重新加载」生效」。
- 更新不改变 `loaded_in`；卡片仍显示「已安装」，靠提示让用户重新加载。

## 9. 安全与边界

- 只信 HTTPS Gitee；不改浏览器配置、不写策略、不碰用户 profile（加载检测只读）。
- zip 路径穿越 / 符号链接 / 超大包全部拒绝，失败只动 staging。
- 托管目录放在应用数据目录，不写「下载」目录，避免被清理工具误删。
- 扩展文件明文：浏览器要求，且不属于用户隐私数据；文档与注释说明。
- 不执行包内任何脚本，只解压、读 `manifest.json` 与图标。
- 卸载只删应用自己创建的目录，不删浏览器里的扩展数据（由用户在浏览器里移除）。
- 打开浏览器只传 `chrome://extensions`，不注入命令行开关、不自动化点击。

## 10. 错误处理

| 场景 | 行为 |
| --- | --- |
| 没探测到浏览器 | 资源行不返回，整卡隐藏 |
| 清单 404 / 超时 | 卡片行内 error，最新版本未知；已下载版本仍可用 |
| zip 404 / 空文件 | 安装失败，保留旧版本，staging 清理 |
| manifest 缺失 / 非 MV3 / 版本不一致 | 安装失败，错误点名原因 |
| 浏览器占用文件（更新） | 换目录失败 → 回滚，提示「请关闭浏览器后重试」 |
| 加载检测读不到配置 | 返回 false，不报错；轮询超时后卡片保持「已下载」 |
| 数据目录不可写 | 复用 `data_dir` 回退；仍失败给明确错误 |

## 11. 测试与验收

Rust 单测（`browser_ext::common`）：

- build-info 解析：正常、缩进 / 空行、缺 `version`。
- 版本比较沿用 `resources` 现有测试。
- zip 校验：合法包、缺 manifest、`manifest_version=2`、版本不一致、`../`、绝对路径、
  反斜杠、符号链接、条目数超限。
- 安装：临时目录断言文件 / 状态 / 图标；更新断言目录替换；失败断言旧版本保留；卸载断言目录消失。
- 加载检测：用临时 profile 目录伪造 `Secure Preferences`，断言命中 / 路径不同 / `location=5` /
  `disable_reasons` 非空 / Windows 大小写不敏感、反斜杠转义等分支。
- 假 Gitee HTTP 服务（复用 `resources` 测试的 `TcpListener` 写法）验证清单抓取 + 下载 + 安装端到端。
- 浏览器探测：纯函数 `first_existing(roots)` 用临时目录断言顺序与缺失。

验证门槛：

- `pnpm build` 绿；`cd src-tauri && cargo test --lib` 绿。
- macOS 实机：设置 → 资源出现插件卡 → 点安装 → 弹窗给出步骤（不自动开浏览器）→ 点 [打开扩展页] / [打开插件目录] → 手动「加载已解压」
  → 2 秒内出现「已安装到 Google Chrome」→ 卡片变「已安装」→ OA 页面 content script 生效。
  更新后扩展页点「重新加载」生效。
- Windows 实机（`TODO(platform-verify:windows)`）：Chrome 探测、打开扩展页、加载检测；
  360 安全浏览器已接入，扩展页为 `se://extensions/`，加载检测待实机走一遍（见文末「风险与后续」）。
- 本机无法点 Chrome UI 时：用临时 profile + CDP `Extensions.loadUnpacked` 验证加载检测
  （已验证 `Secure Preferences` 结构），界面点击由实机人工完成。

## 12. 风险与后续

1. **360 安全 / 极速浏览器**：2026-12-02 补上了 360 安全浏览器（`360se`）：按卸载表
   `DisplayIcon` / `InstallLocation` 定位 exe、扩展页用 `se://extensions/`、profile 读安装目录下的
   `User Data`（兼容 `%APPDATA%\360se6\User Data`），仍靠 `location = 4` + 路径相等判定加载。
   同一次改动把 Edge 也纳入了支持范围（扩展页 `edge://extensions/`，profile 在
   `%LOCALAPPDATA%\Microsoft\Edge\User Data`），因为 `chrome://extensions` 在 Edge 里打不开。
   360 极速浏览器（`360chrome`）未做，仍需 Windows 实机确认「开发者模式 / 加载已解压」入口与
   profile 路径；如果它不支持解压加载，再评估拖拽 CRX。
2. Chrome 会常驻「开发者模式扩展程序」提示，属于 Chrome 行为，文案里说明点「保留」。
3. 解压加载的扩展不会自动更新；用户不点「重新加载」就还是旧版，卡片只能提示，无法强制。
4. 加载检测依赖 Chrome 把 `path` 写进 `Secure Preferences`（Chrome 158 已验证）；若后续版本
   改存储格式，检测会退化为始终 false，界面仍可正常下载 / 引导，不阻塞主流程。
5. 企业策略静默安装（`ExtensionInstallForcelist` + 自托管 `update.xml`）作为后续独立需求，
   需要签名密钥与 HTTPS 更新源。

## 13. 文档与分支

- 同步 `docs/features.md`「设置」下补「资源」小节：两条资源、浏览器探测、安装 / 加载 / 更新 / 卸载。
- 实现分支 `feat/browser-extension-resource`（从 `beta` 开）；不夹带其它进行中的改动。
- 计划文件：`docs/superpowers/plans/2026-12-02-browser-extension-resource.md`。
