# 功能详解

> 来源：原 [README](../README.md) 的「功能」「日志」章节；编码规则见 [AGENTS.md](../AGENTS.md)。

## 功能

### 工作区

- 左侧项目树：分组和「一级项目」（不属于任何分组）混排在同一层，像文件管理器里的文件夹和文件。分组不能嵌套分组，也不能把分组拖进分组；默认分组不可删除，但组内项目可删
- 顶部「+ 新建」打开弹窗：顶部切换「新建分组 / 新建项目」，下面显示对应表单；从这里新建的项目落到一级。分组底部保留「+ 添加项目」：先选项目目录，选好后弹出新建项目表单（目录已带出），从哪个分组点进去，新建的项目就放在哪个分组里。分组与项目都支持拖拽排序：一级条目互相换位、项目在分组之间拖动、组内项目拖到一级或一级项目拖进分组。拖动时按落点实时预览（拖到哪就显示在哪），松手即落位，不用插入横线
- 分组和项目各自带一份 Markdown 笔记、一组加密附件（上传目录统一在「设置 → 附件上传」里配）
- 项目配置：源目录、输出目录。源目录的「打开方式」分体按钮挪到了配置页顶栏右侧（源目录 / 输出目录两行只留「选择」）：左半边固定用默认应用打开（访达 / 资源管理器），右半边是「用某个应用打开」的动作列表，点哪一项就立刻用那个应用打开当前目录，不切换、也不记住上次选了谁，菜单里给默认项标「（默认）」。macOS 列访达、DeepSeek、VS Code、Trae、Cursor、Xcode、IntelliJ IDEA、PyCharm、WebStorm、GoLand、iTerm、终端，图标从各应用的 `.icns` 里取；Windows 列资源管理器、VS Code、IntelliJ IDEA、PyCharm、WebStorm、GoLand、RustRover、Cursor、Trae、DeepSeek、终端、PowerShell，图标用 `PrivateExtractIcons` 从 exe 里取 64px PNG——终端取的是 Windows Terminal 的 `WindowsTerminal.exe`（`WindowsApps\wt.exe` 只是 0 字节别名），`.cmd` 启动器（如 Trae 的 `bin\trae.cmd`）会先解析出它真正启动的 exe 再取图标，否则拿到的是脚本或快捷方式的通用图标。打开失败会弹提示而不是静默无反应；目录不存在时自动退到最近存在的上级目录。Windows 上「打开」统一走 `ShellExecuteW`（也就是资源管理器里双击那条路），不再用 `CreateProcess`——后者必须带 `CREATE_NO_WINDOW` 才不闪黑框，控制台程序因此拿不到窗口（终端、PowerShell 点了没反应就是这个原因）。VS Code / Trae / Cursor 这类 Electron 编辑器改走它们自带的 `bin\code.cmd`、`bin\trae.cmd`（直接给 `.exe` 传目录在部分机器上什么都不发生，由 CLI 负责单实例转发和「在哪个窗口打开」），图标仍然从真正的 exe 上取
- 用 DeepSeek 打开：点 `DeepSeek` 会把当前项目目录交给 DeepSeek Harness——左侧没有这个目录就新增工作区，有就直接选中，并打开该工作区的空白新会话。DSH 侧靠一个独立发布的小插件（[@fengwenshan/dsh-open-workspace](https://github.com/fengwenshan/dsh-open-workspace)，按 tag 构建 zip 发到 GitHub Release 并同步 [Gitee](https://gitee.com/feng_wenshan/dsh-open-workspace) 的 `dist` 分支；「设置 → 资源」优先从 Gitee raw 下载，Gitee 不通再回退 GitHub）：点 `DeepSeek` 先检测本机有没有装 DeepSeek Harness（没装就提示先装）；装了但没装插件、或本地插件版本比远端最新版旧，会提示去「设置 → 资源」下载 / 更新，装完重启一次 DeepSeek 生效（10 分钟内的打开请求重启后自动生效）；DSH 没初始化过（profile 不存在）时会提示先打开一次。手动安装 / 卸载用 `scripts/dsh-plugin-install.sh --zip <zip路径>`（`--uninstall` 卸载）。
- 新建项目时识别类型（Layui / Vue2 / Vue3 / React / SpringBoot / Spring / Struts2 / Java）和版本控制远端（Git / SVN），并做源目录校验；项目名称下方的 Git / SVN 标签和仓库地址都可以点击复制

### 笔记与附件

笔记用 `Vditor` 的即时渲染模式（IR）编辑，单栏所见即所得、边写边排版，交互参考 Typora：标题 / 列表 / 引用 / 表格 / 代码块即时呈现；工具栏末尾的铅笔按钮可在即时渲染与纯源码之间切换。光标落在表格里时，表格右侧会出现一个小工具条，点「↑ 行 / ↓ 行 / ← 列 / → 列」直接加行加列、点「删行 / 删列」删掉当前行或当前列（表头行、表格最后一列不可删，按钮置灰），不用切源码；代码块右上角的语言标签点开就是可搜索的语言选择列表（鼠标悬停在代码块上也会露出入口），选完立即换成对应语法高亮，不用进源码改围栏。内容 500 毫秒防抖后回写配置；切换实体或组件卸载前会把未落盘的修改补交一次。

复制 / 剪切给的是**屏幕上看到的内容**（`text/plain` + `text/html`），不是 Markdown 源码：Vditor 自己的 copy 会把选区序列化成 Markdown，隐藏标记以 `\_`、`**`、反引号的形式进剪贴板，粘到公众号 / 密码管理器里就多出反斜杠（现场反馈：`demo_user@2022` 复制出来变成 `demo\_user@2022`）。现在复制走 IR DOM 的渲染层：去掉语法标记、还原代码块与链接（代码语言一并带上），应用内复制再粘贴能保住格式与围栏语言；源码模式下仍是原生的源码复制。另外从浏览器 / Word / 微信这类带 HTML 的来源粘贴时，Lute 的 `HTML2VditorIRDOM` 会把文本里的 `_` 转成转义节点存进正文；下划线夹在单词中间（`demo_user@2022`）这种多余转义会在粘贴和打开笔记时还原成普通字符，词边界上的下划线（`_init and foo_`，去掉反斜杠会被当成强调）保持转义不动。

Vditor 的运行时资源（lute / highlight.js / i18n / 图标 / 内容主题）不走 CDN：`vite.config.ts` 里的 `vditorOfflineAssets` 插件在 dev 时从 `node_modules/vditor/dist` 直出 `/vditor/dist/*`，构建时拷进 `dist/vditor/dist/*` 随安装包一起发布。

笔记页右侧是「大纲 / 附件」栏（默认显示大纲）：

- **附件**自动列出正文里引用的加密图标 / 图片（`![]()` 与 `<img>` 两种写法都认），显示缩略图、名称、大小，可复制 Markdown、预览大图、下载（解密另存）、重命名（改 alt）和删除（确认后同时移除正文引用与密文 blob）。附件栏不提供手动上传：资源只在笔记正文引用后出现，新增图片请用编辑器工具栏 / 粘贴 / 拖入正文
- 资源清单从正文的 `wst-img` 地址解析（地址里带着目录 / id / 扩展名），不额外存元数据，老笔记打开即生效；正文里没有的资源不显示
- 大小通过后端 `stat_attachment` 读取 WST1 明文头（magic / 版本 / 原始大小），不解密内容；密文文件丢失时卡片标记「文件缺失」，仍可从正文移除引用
- **大纲**解析 Markdown 标题，点击滚动到编辑器对应位置；窗口变窄时侧栏自动收起，右下角悬浮按钮可重新展开

附件从上传开始就是密文：

- 选文件，或把文件拖到「上传」页任意位置（整个内容区都是投放区）；上传时加密成 `<upload_dir>/<uuid>.wst`，先写 `.tmp` 再原子改名，磁盘上不会出现明文副本
- 容器格式 `WST1`：明文头（magic / 版本 / 原始大小）+ 若干 `SM4-CBC(PKCS7)` 帧 + HMAC-SM3 尾。分帧读写，内存占用近似常数，大文件不会整份读进内存
- 上传目录：设置页全局默认目录 → 数据目录下的 `attachments/`（未设置时按需创建；默认目录跟数据库同一个「数据仓库」，不可写时一起回退，见 [配置与数据](data.md)）
- 预览 = 应用内按需解密渲染（图像走 `wst-img` 协议，不生成明文临时文件）；下载 = 解密到指定路径；重命名只改元信息；删除会连同密文 blob 一起删
- `⌘/Ctrl+P` 快速搜索命中附件时也走应用内预览，同样不在系统临时目录留明文副本
- 快速搜索也搜项目：输入关键字后按项目名、分组路径和识别到的 Git / SVN 远端地址做「包含」匹配（支持局部关键字），选中直接跳到该项目；地址在打开搜索时按源目录现查并缓存，不写进项目配置
- 上传与解密进度通过 `attachment-progress` 事件推给界面

笔记里插入的图片（工具栏选图、粘贴剪贴板图片或拖入）同样走加密上传，正文只保存 `wst-img://`（macOS/Linux）或 `http://wst-img.localhost`（Windows）地址，编辑器渲染时由自定义协议按需解密返回，不落明文图片文件；这些图片不占用「上传」页的附件列表，而是显示在笔记右侧的「附件」栏里。

### 项目打包

先识别项目类型（Layui / Vue2 / Vue3 / React / SpringBoot 等）并读出 Git 或 SVN 的远端地址，再决定能不能打包。

SVN 地址取的是「仓库根 + 工作副本在仓库内的路径」（如 `https://host/svn/NewApp/2025/team/oa`），不是只有仓库根的半截地址。顺序是：`svn` 命令行（含 TortoiseSVN / SlikSVN / Homebrew 的常见安装位置）→ 直接读 `.svn/wc.db` 的 `REPOSITORY` / `NODES` 表 → 二进制扫描 `wc.db` → SVN 1.6 的 `.svn/entries`。所以没装 svn 命令行的 Windows 机器也能拿到完整地址，源目录是工作副本的子目录时同样能补全。

打包只对 Layui 项目开放：

```ts
// src/components/ProjectConfig.vue
const canPack = computed(() => projectType.value === 'layui')
```

其他类型不渲染打包按钮；识别为未知类型时提示「未识别到 Layui 项目特征，打包功能不可用。请确认源目录选择正确。」

标题栏只留一个「打包」按钮，产出方式由项目「配置 → 打包排除规则」里的「打包 ZIP 压缩包」勾选控制（`pack_as_zip`，默认勾选）：

- **勾选（默认）**：流式 Deflate 直接写 zip，不落中间产物；zip 内会多包一层输出目录名，条目名按 UTF-8 写入并置位 bit 11
- **取消勾选**：逐个复制到输出目录，复制前会清空输出目录

打包成功后默认打开产物所在目录并选中产物（macOS Finder / Windows 资源管理器）：ZIP 打包选中的是 zip 文件，复制方式选中的是输出目录。这个行为由项目「配置 → 打包排除规则」里的「打包后在 Finder 中显示 / 打包后在文件资源管理器中显示」控制（`pack_reveal_output`，默认勾选），关掉后不再弹文件管理器。

打包用**排除规则（黑名单）**：命中规则的文件不进包，其余文件全部打包。规则放在**项目「配置 → 打包排除规则」**里，每个 layui 项目一套；项目没单独配置时沿用全局默认规则（`AppConfig.default_exclude`），「恢复默认」就是清掉项目覆盖、重新继承默认。规则按 `.gitignore` 语法原样保存，支持 `!` 重新包含。

默认排除集：

```
.*            # 隐藏文件/目录：.git、.svn、.idea、.vscode、.DS_Store…
docs/**       # 文档目录
*.md
*.scss
*.less
*.map
*.test.js
*.spec.js
__tests__
node_modules
*.zip
```

- `.` 开头的隐藏文件/目录默认全部排除；`_` 开头不再默认跳过，按普通文件打包，要排除就在项目里自己加 `_*`
- 默认只排除开发期产物与打包垃圾；`html`/`css`/`js`/图片/字体/`.thm`/`.tjs`/`.dotm`/`.docx`/`.doc`/`.cab`/`.ftl` 这些运行时资源不用再登记，新增类型默认就会进包
- 黑名单不保底：清单外的开发文件（`*.ts`、`*.vue`、`package.json`、`*.psd`、`*.pdf`、`*.log`…）也会进包，介意就在项目里补规则
- 规则语法与 `.gitignore` 完全一致：不带 `/` 的名字匹配任意层级（`*.md`、`.git`、`node_modules`）；带 `/` 的从源目录锚定（`/dist/`）；结尾 `/` 只匹配目录（`docs/`）；`**` 跨层级（`**/__tests__/**`）；`!` 表示重新包含（`!README.md`）；`#` 开头是注释
- 与 gitignore 一样：被排除的目录整棵剪掉，目录里的文件不能用 `!` 再包含回来
- 规则清空 = 不排除（全部打包）。项目配置页因此把「清空」处理成回退到默认规则，避免把 `.git`、`node_modules` 一起打进包
- 含空格的目录 / 文件由项目里两个勾选控制（`pack_skip_spaced_dirs` / `pack_skip_spaced_files`），默认都勾选跳过；取消勾选后对应条目也会进包。下面的「打包后在 Finder / 文件资源管理器中显示」控制打包成功后是否定位产物

默认规则定义在 `src-tauri/src/models.rs` 的 `DEFAULT_EXCLUDE`，带版本号（当前 `DEFAULT_EXCLUDE_VERSION = 4`）：老配置（没有 exclude 字段）加载时补上完整默认集；版本 1 → 2 追加测试规则（`*.test.js`、`*.spec.js`、`__tests__`），版本 2 → 3 移除 `_*`（`_` 开头的文件默认进包），版本 3 → 4 追加 `docs/**`，用户自己删掉的其它规则不会被重新塞回去。项目级覆盖存在 `ProjectConfig.pack_exclude`（`None` = 继承全局默认），打包时前端取「项目规则非空 ? 项目规则 : 全局默认」传给后端，空数组不会直接传给打包器。旧版的白名单字段 `pack_include` / `default_include` 不再读取（白名单无法等价翻译成黑名单），升级后项目回落为继承新的默认排除规则。

遍历由 `ignore::WalkBuilder` 完成，标准过滤全部关闭、不跟随符号链接；排除规则用 `ignore::gitignore::Gitignore` 编译成 `.gitignore` 语义的匹配器，目录命中时在 `filter_entry` 里整棵剪掉，文件再按同一匹配器过滤。含空格的目录 / 文件按项目勾选处理（默认跳过）。输出目录与 zip 自身通过 `extra_excludes` 整棵子树剪掉，避免上一次的产物被再打一遍。

打包过程中通过 `pack-progress` 事件推送进度，阶段依次为 `scanning` → `cleaning` → `copying` / `zipping` → `done`。

打包 ZIP 成功后会把这个 **zip 文件本身**发到指定钉钉群：项目「配置 → 钉钉通知」里可以按群名关键词搜群、从结果里选一个（也可以直接粘 `openConversationId`），留空就不发。普通打包成功、打包失败、或 zip 产物缺失时改发一条 Markdown 说明（项目名、类型、文件数、耗时、产物路径、机器名，失败带原因）。发送走本机 `dws`（DingTalk Workspace CLI）：需要先 `npm i -g dingtalk-workspace-cli` 安装、再 `dws auth login` 登录一次；配置页会显示「未安装 / 未登录 / 已登录 vX」的实时状态。普通消息最多等 60 秒、带文件最多 6 分钟（dws 文件直传最低保留 5 分钟），发送失败不影响打包结果，界面弹提示。群 ID 跟项目数据一起存在加密的 `payload` 列里；配置页的「发送测试」可以直接验证群 ID 和登录态。「消息带「AI 发送」角标」默认勾选（钉钉默认行为），去掉勾选就传 `--ai-tag=false` 让消息不带角标。钉钉文件消息上限 20MB（`media/upload` 与 dws 都卡这条线）：zip 超过 20MB 时不硬传，改为发一条文字通知并在界面说明原因。

### 代理（VPN）

底层只调 openconnect，不依赖 Cisco AnyConnect 客户端或 OpenConnect GUI。

左栏是配置列表，可以存多份配置（服务器、账号、协议、规则各自独立）；删除只拦「正在用这份配置连接」的那一份——连着 A 也能删 B，删完 A 的隧道照常跑（worker 启动时已经把参数拿到手）。

同一时间只有一条连接：选中的配置不是当前生效的那份时，详情页只显示它自己的状态（未连接），不会把正在生效那条隧道的地址、服务端下发范围和布线提示挂到它下面；点「切换（需断开重连）」连上之后才显示它自己的隧道与分流。断开后也不再保留上一次会话的隧道参数（`status.json` 里残留的字段不参与展示）。

连接器来源按平台区分：

- **Windows 只认安装包内置的 openconnect**（`src-tauri/resources/apps/openconnect/openconnect.exe` + 同目录 `wintun.dll`）。不扫描注册表、常见安装目录或 PATH，也不提供「指定外部 openconnect」入口，避免把来源不明的二进制拉进提权进程。内置副本缺失时直接报错并提示重装。
- **macOS 也只认安装包内置的 openconnect**（源码在 `src-tauri/resources/openconnect-macos/openconnect`，安装包里映射到 `Contents/Resources/apps/openconnect/openconnect`）。和 Windows 一样不读 Homebrew、常见安装目录或 PATH，也不提供「指定外部 openconnect」入口；内置副本缺失或跑不起来时直接报错并提示覆盖安装。这份二进制是静态链接 GnuTLS 的自建产物（构建步骤见 `src-tauri/resources/openconnect-macos/README.md`），运行时只依赖 macOS 系统库，不受 `brew upgrade` 影响，也不再要求用户装 brew。
- macOS 旧版本留下的路径登记（`<data>/vpn/openconnect-path.txt`）和副本/软链（`<data>/apps/openconnect/`、`<data>/connectors/openconnect/`）会在下次检测时清理；清理后只用内置副本，内置副本缺失就回到安装引导。**「选择安装目录」入口在 macOS 与 Windows 上都不再提供**（界面与命令层逻辑只在尚未支持的 Linux 实现里保留）。

判定可用性的方式是真正执行一次 `openconnect --version` 并解析版本号，而不是看文件存在与否 —— 解压后缺依赖 DLL 是很常见的情况，光看路径会把跑不起来的二进制当成可用。

**子进程统一钉死 C locale**（`process::apply_c_locale` / worker 入口的 `pin_child_locale`）：openconnect 9.x 会按系统语言翻译输出，中文机器上 `--version` 打的是「OpenConnect 版本 v9.21」，worker 靠的 `Login failed` / `CSTP connected` / `Set up tun device failed` 也会跟着变中文。终端里跑（`LANG=C.UTF-8`）一切正常，打包成 .app 从 Finder 启动时环境里没有 `LANG` / `LC_ALL`，gettext 退回系统语言，版本行解析不到英文前缀，界面就误报「未找到 openconnect，请先安装」——`which openconnect` 却指向 `/opt/homebrew/bin/openconnect`。所以凡是输出要被解析的子进程都显式带 `LC_ALL=C`（并删掉优先级更高的 `LANGUAGE`），版本号解析也不再依赖英文 `version` 单词；拉起用户的编辑器 / 终端这类可见程序不带这个环境，保留用户自己的语言设置。

支持的协议：`anyconnect`、`nc`、`gp`、`pulse`、`f5`、`fortinet`、`array`。

#### 配置的增删改

新建 / 编辑配置先乐观更新列表，再整份落盘（`config.json` + `ws-workbench.db` 的 diff）；**落盘失败就不算成功**：列表退回改动前的状态，弹窗保持打开、表单内容不丢，并弹出失败原因（同时写进 VPN 抽屉日志），改完可以直接重试。之前失败只写抽屉日志，界面上看起来「创建成功、弹窗却不关」，重启后那条配置还消失了。

#### 规则分流

分流的配置单位是**规则集**，每个 VPN 配置绑定其中一个。

- 规则类型有三类：`DOMAIN`、`DOMAIN-SUFFIX`、`IP-CIDR`；出口只有 `DIRECT`（直连）与 `VPN` 两种。`IP-CIDR` 的值可以是单个 IP（自动按 `/32` 处理）或 CIDR 网段，例如 `192.168.6.115`、`192.168.6.0/24`
- 路由注入模式没有「按连接判定」这一步：`VPN` 规则只负责把命中的域名送进隧道，未命中的一律直连
- `DIRECT` 规则是**例外**：同一域名下取最具体的规则（后缀越长越具体；长度相同时 `DOMAIN` 比 `DOMAIN-SUFFIX` 具体）。所以 `DOMAIN-SUFFIX example.com → 走 VPN` 再加 `DOMAIN hlwapi.example.com → 直连`，就只有 hlwapi 不进隧道；规则在列表里的先后不影响判定。例外域名的解析照常走规则里的 DNS（答案来自 VPN DNS），只是不会被注入隧道路由
- `IP-CIDR` 不需要 DNS：连接完成就立刻把命中网段装成隧道路由，适合「内网网站只给 IP、没有域名」的场景。判定按最长前缀（`/24` 比 `/16` 具体），前缀相同时先出现的规则胜出；`DIRECT` 例外用更具体的直连路由表达（例如 `192.168.6.0/24 → VPN` 再加 `192.168.6.9/32 → DIRECT`，只有 `.9` 直连）
- 显式配置优先：规则里写了的网段一律按规则注入，不会因为「看起来像本机局域网」而自动跳过。如果规则恰好覆盖本机所在网段，那个网段的流量会进隧道（通常就访问不到了），断开连接时路由自动还原——所以别把本机局域网写成 `VPN`
- 历史 `IP-CIDR` 规则从本版本起生效；`DOMAIN` / `DOMAIN-SUFFIX` 里写 IP 的旧写法仍然不生效（弹窗会提示改用 IP 类型）
- 规则热更新不需要重连：改完点「完成」立刻重新布线。之前解析过的名字会按「DNS 答案账本」里记下的答案补注入 `/32`（macOS 由转发器记账，Windows 由缓存扫描记账），所以即使应用缓存着旧答案、不再发查询，「改成走 VPN / 改成直连」也会立即生效
- **严格规则模式**：走 VPN 的唯一依据是规则。服务端下发的默认域名（`CISCO_DEF_DOMAIN`）与 split-include 网段**不会自动并入**，只在「当前生效的分流」里展示（仅展示、不生效），方便把「服务端说内网在哪」和「客户端实际接管了什么」对照起来看；规则为空时不接管任何流量
- 保存前校验规则语法，可以预览一条规则对指定「域名 / IP」的判定结果
- 右侧规则列表可编辑（点编辑按钮或双击整行，原地改，顺序不变）、可逐条启用/禁用（默认启用）；禁用的规则不参与分流但保留在列表里。编辑一条被禁用的规则并保存后，它会变成启用

三种代理模式，已连接时也能运行期切换（都是本地布线，点了就生效）：

- **规则模式（默认）**：不抓包、不抢默认路由、不改系统 DNS。命中「走 VPN」的域名交给 VPN DNS 解析，解析出来的内网 IP 装 `/32` 路由指向隧道；`IP-CIDR` 规则命中的网段直接装成隧道网段路由，不经过 DNS。默认路由和系统 DNS 都不动，结构上不可能「一连上就全网断」。服务端下发的内网范围只做展示（见上方「严格规则模式」），不参与布线。
  - **macOS**：写 `/etc/resolver/<域名>` + 本机 DNS 转发器，转发器把应答回给应用**之前**就装好 `/32`，没有时间差。转发器绑 `127.0.0.1` 的**随机高位端口**（resolver 文件用 `port` 字段指过去），**不占 53**：Clash/dnsmasq 继续用自己的 53，不会因为 Vpn 先起来就把它们的 DNS 挤掉（之前「先试 53、失败再换端口」的写法一样会抢）。
  - **Windows**：用 NRPT（`Add-DnsClientNrptRule`）把这些域名的解析交给 VPN DNS。**不用本机转发器、也不占 53**：Windows DNS Client 不会把指向回环地址的 NRPT 查询送出来（`127.0.0.1` / `127.0.0.2` 实机都是 2.5 秒零查询），所以 Clash / dnsmasq / AdGuard 继续用它们的 53，我们不抢也不被抢。子域路由改为「扫系统 DNS 缓存 + 每 15 秒主动解析」补齐，首个请求可能失败一次、约 3 秒后重试即通；缓存扫描看到的答案同样记进「DNS 答案账本」（热更新时 teardown 要清空 DNS Client 缓存，没有这份记账，删掉直连例外就又要等应用重新解析）。命名空间与 `NameServers` 都没变时不重写 NRPT，写完还会校验一遍（缺了后缀规则就重写一次）——每次「删光再写」都会让 DNS 客户端读到半张策略表，系统日志会记 `Name resolution policy table has been corrupted`。
  - **系统代理会绕开按域名分流**：浏览器把请求交给本机 HTTP 代理（Clash、Surge、公司代理）后，解析发生在代理内部，NRPT / `/etc/resolver` 管不到；代理用自己的 DNS（常见 `8.8.8.8` / DoH）把内网域名解析成公网地址，表现就是「用 IP 能开、用域名打不开」。连接时检测系统代理（Windows 读 WinINET 注册表，macOS 解析 `scutil --proxy`），规则里的域名只要有一个不在代理绕过列表里，就把缺失域名写进 worker 日志，并在代理页顶部显示一条可关闭的提示：`系统代理 127.0.0.1:7897 已开启，设置相应的规则绕过代理即可`——提示只说动作，不列条目、不给复制按钮。只提示，不改用户的代理设置。
- **全局模式**：`0.0.0.0/1` + `128.0.0.0/1` 两条半默认路由指向隧道，系统 DNS 改成 VPN DNS。装完立刻验证系统解析器还能解析，不通就整段回滚（路由与 DNS 一起还原）。本地直连网段比 `/1` 更具体，自动保持直连。
- **直连模式**：只建隧道，不接管任何流量。
- **VPN 地址池始终走隧道**：不管哪种规则模式，服务端下发的 `ip4` + `mask` 会算成一个网段（如 `192.168.136.0/22`）注入隧道。同一隧道里的其他客户端都在这个池子里，漏了这条就是「同事 ping 不通我」——请求进得来，回包却从物理网卡出去。Cisco 客户端会自动装这条，我们是显式装的。

`DOMAIN-KEYWORD` / `PROCESS-NAME` / `DST-PORT` / `RULE-SET` 需要按连接抓包或按进程判定，路由注入模式没有落点，保存时直接报错并提示改法，不会再「显示已启用但从不生效」。

#### 关机 / 换网 / 代理长连接

三个「隧道本身没坏、但用户以为规则失效」的场景，macOS 与 Windows 用同一套处理：

- **关机 / 重启 / 注销前先断开**：在系统终止流程里同步写停止请求，最多等 4 秒让 worker 撤掉路由与解析器配置再放行。Windows 走 `WM_QUERYENDSESSION` 子类过程；macOS 走 `RunEvent::Exit`（`applicationWillTerminate → LoopDestroyed`，loginwindow 会等本进程退出，所以这几秒等于「先断开再关机」）。Windows 上不返回 `FALSE` 拦关机：`lParam` 区分不出关机 / 重启 / 休眠，拦下来再自己发起容易把重启变成关机。超时也放行，残留交给下次启动的 `cleanup_stale` / `restore_stale` 兜底；强制关机、断电这类系统不给收尾机会的情况拦不住。4 秒预算的前提是断开路径已批量化：Windows 一次 PowerShell 删完本会话的所有隧道路由，实测清理 3~4 秒；批量化之前逐条删要 6~8 次进程，2.5 秒预算几乎必然超时。
- **换网自动重连**：主进程的 `netwatch` 监听网络变化（Windows 同时挂 `NotifyUnicastIpAddressChange` 与 `NotifyRouteChange2` 两份回调，macOS 每 2 秒取一次 `getifaddrs` 指纹），换 Wi-Fi / 拔网线 / 改 IP 后发 `network://changed`。VPN 已连接时自动写 `restart.flag`，由 worker 在原地重新拨号：不重新提权、不弹密码。
- **断网时不重拨**：没有物理默认网关就算离线，拨了也必然失败，只记一行日志等网络恢复；恢复后由下一次变化触发。两次自动重拨之间至少隔 15 秒，防止地址事件连着来时打成重拨风暴。隧道网卡自己的上下线不算换网（否则「连上 → 触发 → 重拨」死循环），判定只看物理网卡，Windows 上还按驱动描述排除伪装成「以太网 2」的 VPN 虚拟网卡。
- **手动「检查网络」补位**：自动检测看不到「网关没变但隧道已经死了」——合盖唤醒、同名 Wi-Fi 换到另一台 AP、服务端静默踢线都属于这种。连接成功后详情页工具栏会出现「检查网络」按钮（`v-if` 含 `networkBusy`：重拨期间仍然显示、只是禁用；静止的未连接状态下整颗按钮不存在）。点击后比对连接时的默认出口，变了就直接重拨、不再探活（旧隧道必然不通）；没变时通过隧道向 VPN DNS 发一条 DNS 查询，收不到应答也重拨。
- **DTLS 记忆**：openconnect 在 DTLS 握手出结果之前不配置隧道（要用它做 MTU 探测）。服务端下发的 UDP 端口被拦、又没有 ICMP 回绝时，这段空转要 12~20 秒（实机两次测量）。从认证完成起 5 秒还没开始配置隧道，就不再等 openconnect 自己报错（实测它卡满 12 秒才吐 `Resource temporarily unavailable`），直接杀掉带 `--no-dtls` 重连一趟；这一趟沿用上一趟的网络快照，不重查。隧道建好但 DTLS 超时过，就在会话目录记一条 `dtls.state`，之后的连接会自动加 `--no-dtls`（记录只存时间戳，不带网络指纹）；记录会失效于两种情况：某次连接既没跳过 DTLS 也没被拖慢（`!dtls_skipped && !dtls_slow`）、或者超过 24 小时（到点即作废，文件留到下一次成功连接才删掉）。换网时**不再**清这条记录：新网络多半同样拦 UDP，重试一次要白等十几秒；记录只是让这段时间继续走 HTTPS、少一点吞吐。
- **点名「绕过规则的已有连接」**：路由注入只影响新连接，nginx / 数据库客户端这类长连接建立于布线之前，改路由也带不进去。worker 每 60 秒扫一次已建立的 TCP 连接：远端落在隧道路由里、本地又不是隧道地址的，在日志里点名进程与远端地址（Windows `Get-NetTCPConnection`，macOS `lsof -nP -iTCP -sTCP:ESTABLISHED -F pcn`），提示「重启这个程序后新连接才会按规则走」。nginx 自己配的 DNS（`resolver` / DoH）同样拦不住，日志里给的是同一条建议。

#### 系统通知

四个「状态真的变了」的时刻发一条**系统通知**（Windows 通知 / macOS 通知中心），窗口最小化到托盘、或者用户切到别的应用时也能知道结果：

- **连接生效**：`phase` 从非 `connected` 跳到 `connected` **并且** `ready` 置上（不是点完按钮就发，也不是布线完成就发）。`ready` 分两层：分流首批内网地址注入隧道之后，再从本机对已注入的内网地址做一次真实 TCP 探测（443 / 80），**连上、或对端回了 RST（端口没监听但回包证明链路通）**才置上；内网地址全都不响应时，直接向 VPN DNS 发一次 UDP 查询，收到任何应答（含 NXDOMAIN）就说明隧道本身通（不能用 TCP 连 53：实机这条路一个包都收不到；单次探测 250 毫秒超时、DNS 探测 400 毫秒，内网服务不在 443/80 的现场因此只需 1 秒左右，而不是干等满 6 秒）——路由装进内核不等于隧道能收发（探测与那轮「补扫系统 DNS 缓存」并行，不等扫描跑完；补扫超过 1.2 秒就先按已注入的地址置就绪，补扫后到的地址照常补注入）。没有域名规则时随 `connected` 一起置 true；探测 6 秒都没回应、或总共等满 10 秒仍未就绪，就按已连接处理并记一行日志（地址已注入但没探通，和压根没有可注入地址会分别记，方便现场判断）。没有它就会出现「提示已连接、打开内网却打不开」——现场实测通知比首个可用地址早 7 秒
- **断开生效**：从 `connected` 落到 `disconnecting` / `disconnected`。`disconnecting → disconnected` 算同一次断开，只报一条；本来就失败或没连上的不报
- **规则生效**：规则热更新写进会话目录之后
- **代理模式生效**：`applied_mode` 在已连接状态下发生变化才算；连上那一拍 worker 会把 `applied_mode` 一起写进去，不能当成用户切了模式

这些通知由 **Rust 侧的状态轮询线程**发，不是前端在 `watch` 里调命令：窗口收进托盘、webview 被销毁时同样要提示；判定用「和上一次的状态快照比」，状态文件每 600ms 重复写同样的内容不会连环弹。通知都在独立线程里发（起一次 PowerShell 要几百毫秒），不占状态轮询和命令线程。界面上不再额外弹卡片，只走系统通知。

实现不依赖第三方通知库：Windows 用 PowerShell 调 WinRT 的 `ToastNotificationManager`（AUMID 固定为 `WsWorkbench`），macOS 用 `osascript -e 'display notification … with title … sound name "default"'`（带提示音，避免只闪一下被漏看）。Windows 的脚本通过 `-EncodedCommand`（UTF-16LE + base64）传给 PowerShell，而不是 `-Command` —— toast 的 XML 属性必须带双引号，走命令行转义时会被吃掉（`LoadXml` 报 `0xC00CE502`），编码方式零转义、也不受控制台代码页影响。

**Windows 上这条路并不保证成功**：Win11 24H2/25H2 起，便携 exe（没有 MSIX 包身份、也没有同 AUMID 的开始菜单快捷方式）调 `CreateToastNotifier` 会直接报 `0x80073D54`「该进程没有程序包标识符」——第三方库 `notify-rust` 报的是同一个错，实测过；而在放行 toast 的机器上，`Show` 也可能被系统静默吞掉。所以：

- 每次触发都会把结果写进 VPN 日志：`[通知] 已向系统提交「…」` 或 `[通知] 系统通知「…」发送失败：…`；
- 发送前会按当前用户注册一次 AUMID（`HKCU\Software\Classes\AppUserModelId\WsWorkbench`，写 `DisplayName`/`IconUri`/`ShowInSettings`，免管理员、可反复写），让系统设置里能看到这个应用，降低被静默丢弃的概率；
- 不用托盘气泡兜底：`NotifyIcon.ShowBalloonTip` 在同一台机器上既不弹也不报错（通知历史里查不到记录），指望不上。

#### 权限与进程拆分

建虚拟网卡、改路由表都要管理员权限，但让 GUI 常驻管理员既危险又每次启动弹窗，因此拆成两个进程：

- 主进程（普通权限）读配置、探测连接器、把请求写进会话目录、拉起 worker、轮询状态文件
- worker（管理员权限）独立进程，负责建隧道、按规则下发分流、守护、退出时回滚

提权方式按平台区分：

- Windows：`schtasks /Create /RL HIGHEST /F` 注册计划任务 `WsWorkbenchVpnWorker`，之后免 UAC。
  任务可用（存在且指向当前 exe + 当前会话目录）时连接直接 `schtasks /Run`，不弹任何框；
  **不可用时不再单独预注册**，而是把「注册任务 + 拉起 worker」合并进同一次提权批处理
  （`create-task-and-launch`）：这一次 UAC 同时把任务修好，下一次连接起就不再弹。
  `/F` 会把指向旧路径的过期任务直接覆盖掉，所以「移除旧任务」也是自动的，不需要用户点按钮。
  界面上**不再有「提权方式」区块**（原先的「注册免 UAC 任务 / 移除任务」按钮已撤掉）：
  整个生命周期跟着「连接」按钮走，状态只体现在日志里（`[启动]` / `[elevate]` 行）。
  注册失败（组策略禁止建任务）不影响本次连接，schtasks 的原始输出落在会话目录的
  `create-task.log` 里；这种机器只能每次连接弹一次系统授权框。
- macOS：`osascript ... with administrator privileges`。macOS 没有类似「注册计划任务免 UAC」的持久授权机制，所以**每次点「连接」都会弹一次系统授权框、要输一次密码**；断开后 worker 会自行收尾退出，不常驻 root 进程。这是刻意的取舍：少一次输密码就得常驻特权进程或写 sudoers 免密，安全面更大。

> 换新包时**覆盖解压到同一个目录**，任务的 `/TR` 里 exe 路径不变，升级后也完全不会弹 UAC；
> 解压到日期命名的新目录则会多一次 UAC（这一次会把任务挪到新路径）。

两个进程之间没有管道可用（提权进程拿不到父进程的句柄），IPC 全部靠会话目录里的文件。

#### 路由与脚本

下发路由不解析 `netsh` / `route print` 的文本输出，本地化后那套输出会解析失败。Windows 侧用 JScript（cscript）执行脚本，路由 / DNS / 网卡一律通过 PowerShell 的 `Get-NetRoute` / `New-NetRoute` / `Get-NetAdapter` / `Get-DnsClientNrptRule` 拿结构化结果；macOS 侧用 `route` / `ifconfig` / `netstat`。

- 装隧道路由：Windows `New-NetRoute -NextHop 0.0.0.0 -PolicyStore ActiveStore`（on-link，不落持久化路由表），macOS `route -n add -interface <utun>`；先判存在再建，重复调用幂等
- 删路由：Windows `Remove-NetRoute`，macOS `route -n delete`
- 半默认路由崩溃清理：只删**同时满足**「前缀是 `0.0.0.0/1` / `128.0.0.0/1`」且「网卡驱动描述像 VPN（Wintun / OpenConnect / TAP / AnyConnect）」的条目，不误伤 WireGuard、OpenVPN 这类同样用 `/1` 的客户端
- 按域名解析：macOS 写 `/etc/resolver`，Windows 写 NRPT。清理时都只删自己写的：macOS 靠清单文件 + 内容校验，Windows 只认 `DisplayName` 前缀 `ws-workbench:`
- 全局模式的 DNS：macOS `scutil` + `networksetup`（两处都改，`OverridePrimary`），Windows 只改隧道网卡（`Set-DnsClientServerAddress`），断开时复位成自动获取

生成的 vpnc-script 必须是纯 ASCII：Windows 那份由 cscript 按 ANSI 代码页解码，混入非 ASCII 字节会直接编译失败。脚本里用 `WS-WORKBENCH` 作为标记行，清理时据此定位自己写入的条目。脚本只负责配接口地址 / MTU、给 VPN 服务器加防环主机路由，并把 `TUNIDX`、`INTERNAL_IP4_*`、`CISCO_DEF_DOMAIN`、`CISCO_SPLIT_INC_*` 等参数回报给 worker —— 默认路由、DNS 与分流布线全部由 worker 按模式接管。

Windows 上的虚拟网卡由 Wintun 驱动提供（`src-tauri/resources/apps/openconnect/wintun.dll`），macOS 用系统自带的 utun。DNS 分流用到的 NRPT 由 `Dnscache` 服务执行，服务没跑时自动退回「只给隧道网卡配 DNS」并记录日志。

#### 凭据

密码不在命令行里传（进程列表可见），走 stdin 交给 openconnect 的 `--passwd-on-stdin`。落盘前加密：

- Windows：DPAPI，密文形如 `dpapi:<hex>`，解密时带 `CRYPTPROTECT_UI_FORBIDDEN`
- macOS：钥匙串，密文形如 `keychain:<key>`，服务名 `ws-workbench-vpn-<key>`

#### 安装引导

openconnect 探测失败时，代理页给出按平台区分的安装引导：macOS 与 Windows 都只说明内置副本缺失/无法启动并提示覆盖安装，不引导下载外部二进制；Linux 给发行版安装命令。macOS 与 Windows 都不再提供「选择安装目录」，内置副本缺失只能重装。

### 系统

左侧图标栏第四个工具（`⌘/Ctrl+4`），四个页签：

- **软件卸载**：Windows 读注册表 `Uninstall` 键（HKLM 64/32 位、HKCU），macOS 扫 `/Applications` 与 `~/Applications`；列表显示图标、名称、版本、发布者、大小与安装日期，支持按名称/发布者搜索，按名称、大小、安装日期排序（顺序记在本地）；图标批量取不到时退回名称首字母色块。右击表格行弹出「卸载 / 打开安装目录」（系统应用禁用卸载；安装目录由后端按注册表 `InstallLocation`、`DisplayIcon`、卸载程序目录兜底解析，macOS 打开 `.app` 所在目录），不设操作列；纵向滚动条只出现在内容区，表头单独一行、不随内容滚动被压住。点「卸载」打开独立卸载窗口（820×560，macOS 隐藏标题、红绿灯浮在内容上；Windows 自绘标题栏，与主界面一致）：按「程序文件 / 支持文件 / 缓存文件」列出关联文件——程序文件 = 主 `.app` + Spotlight/兜底目录找到的同 id 副本，支持/缓存复用残留规则；带大小、版本、置信度：默认只勾缓存/日志/崩溃报告（可重建）和必须卸载的应用本体；设置、账号、插件配置等用户数据默认保留，点「彻底删除（含用户数据）」或手动勾选才会清理，low 只列出不勾选，底部「全选」可全选，应用本体始终必选。点「确认删除」先只读检测是否在运行：不在运行直接执行；在运行弹二次确认（进程数与进程名），点「强制退出」先按平台正常退出（macOS `NSRunningApplication.terminate()`、Windows `CloseMainWindow()`），3 秒内退不干净就逐进程强杀（macOS `SIGKILL`、Windows `taskkill /PID … /T /F`），每 250ms 重新检测并补杀重启出来的新进程，全部进程消失后才继续（总上限约 20 秒，退不干净即中止并提示）。随后先跑应用自带卸载程序（macOS 主 `.app` 移入废纸篓；MSI 的 `/I` 自动换 `/X`，需要时一次 UAC），卸载完成后自动再扫一次残留——仍有残留就回到勾选页（提示「卸载已完成。重新扫描到 N 项残留」，主按钮变「清理残留」），没有残留直接进结果页——再按本次扫描白名单删除勾选的关联文件：卸载程序已删掉的路径记「跳过」不算失败，需 root 的条目走一次合并授权；结果页给出删除/跳过/失败明细，失败项可在结果页「重试清理」，卸载/删除后主列表自动刷新。运行中的应用本体不出现在列表里，命令层也会再拦一次——不能卸载自己。
- **卸载 ws-workbench 自己**：macOS 安装包（DMG）里带「卸载 ws-workbench.command」。DMG 根目录另外还有「安装说明.txt」和「安装 ws-workbench.command」：双击后者会自动把 app 复制到 `/Applications`、执行 `sudo xattr -cr /Applications/ws-workbench.app` 清除隔离属性（未公证的包直接双击会被 Gatekeeper 拦成「已损坏」/「无法验证开发者」）并启动。卸载双击后先正常退出应用，退不掉会询问是否强制退出；**所有相关进程归零后才继续**，否则直接报「卸载失败」且不删除任何文件。继续后列出应用本体、数据目录、附件上传目录、剪贴板图片和 WebView 缓存，并弹出多选勾选：设置/数据库/剪贴板历史、附件目录、缓存/日志/偏好设置三类，默认**全部不勾（保留）**，勾选的类别二次确认后删除（附件/数据库删除后不可恢复）。自定义到应用数据目录之外的附件目录只提醒、不自动删；真实路径由应用启动/保存设置时写入 `uninstall-info.txt`（纯路径，不含密钥）。Windows 继续使用安装器自带的标准卸载器（设置 → 应用 → 卸载），安装包里的 NSIS 钩子会在删文件前检查 `ws-workbench.exe`（在运行就问是否强制退出，退不掉直接中止）、读取同一份 `uninstall-info.txt`，并调用 App 写在数据目录里的 `uninstall-choose-data.ps1` 显示同样的三类多选框；勾选结果写在 `%APPDATA%\ws-wb-uninstall-selection.txt`，NSIS 按结果删除、未勾选一律保留，自定义附件目录只提示不删；静默卸载/勾选脚本缺失/调用失败都按保留数据处理。
- **屏幕休眠**：阻止系统空闲睡眠（参考 Amphetamine 的公开电源断言方案），并支持「自动保持规则」（Triggers）：指定 App 运行时 / 接通电源时 / 连接外接显示器时自动保持，条件失效自动释放；手动开启优先，规则只释放自己开的会话。规则存 `<data_dir>/sleep-triggers.json`，后台 5 秒探测一次（`sysinfo` 进程列表、`pmset -g batt` / `GetSystemPowerStatus`、CoreGraphics 活动屏幕数 / `GetSystemMetrics(SM_CMONITORS)`），全部只读、不需要管理员权限。macOS 用 IOKit `IOPMAssertionCreateWithName`（`PreventUserIdleSystemSleep`，不勾「允许显示器睡眠」时再加 `PreventUserIdleDisplaySleep`，断言名 `ws-workbench Keep Awake`）；Windows 用专用线程持有 `SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED [| ES_DISPLAY_REQUIRED])`。时长按会话式菜单选（参考 Amphetamine 的「开启新会话」）：不限时 / 5·10·15·20·25·30·45 分钟 / 1·2·3·4·6·8·12 小时，或自定义小时+分钟，点时长立即开始一个会话，到点自动释放（状态查询还有一道惰性回收）；不需要 root / 管理员，也不做登录级保活；退出应用（Cmd+Q、托盘退出、关机注销，含更新后的自动重启）会一并释放断言，不会把「屏幕不休眠」留在系统里。
- **Hosts**：把系统 hosts 的完整内容直接读进等宽编辑器，想加什么行就加什么行，`⌘/Ctrl+S` 保存整份文件（保存前自动备份 + 一次系统授权，取消不会改动文件）。路径固定：macOS `/etc/hosts`，Windows `%SystemRoot%\System32\drivers\etc\hosts`；「备份 N」可展开最近 30 份备份并还原（路径见「打开目录」按钮的提示）。编辑器是 Monaco（VS Code 内核，本地打包、首次打开 Hosts 页签时懒加载）：行号对齐、注释 / IPv4 / IPv6 / 主机名高亮、非法地址标红，支持撤销重做、查找替换（`⌘/Ctrl+F`）、多光标与右键菜单；编辑区跟随应用的亮 / 暗主题切换（暗色下深底浅字，与切主题前已打开的编辑器同步）。非 UTF-8 的 hosts 会拒绝编辑，避免写坏原有内容；CRLF 文件会保持原来的换行风格。
安全约束：普通删除只进废纸篓；需 root 的条目走一次提权批处理（`rm -rf` / `Remove-Item`，不经过废纸篓，删除前会明确提示）；所有路径过白名单校验，`/`、主目录、`/System`、`/usr`、`C:\Windows` 等硬拒绝；`pkgutil` 安装收据只读展示；系统应用（SIP / `com.apple.*`）不提供卸载。macOS 的废纸篓走 `NSFileManager` API，不会弹「控制 Finder」的自动化授权。屏幕休眠不碰合盖与主动睡眠。

已知限制：Windows 侧只做了代码审查与交叉编译尝试（本机缺 MSVC SDK，第三方 `ring` 构建失败），未实机跑卸载/UAC/强制退出；残留以精确匹配为主，深扫可能漏报（不认识的自定义目录名）也可能多报（通用名字的目录），所以 low 条目默认不勾选；强制退出会连同 bundle 内的 helper/XPC 一起 `SIGKILL`、可能丢掉未保存的数据（二次确认里已提示），仍有进程退不掉时卸载会中止并提示手动退出；卸载窗口的关联文件清单已过滤 `~/.Trash`，不会顺手清空废纸篓；macOS 登录项在未授权「自动化」时只读。

**托盘快捷面板**：右键点菜单栏/任务栏图标弹出柠檬式的无边框小面板（`quick.html`，360 宽，高度随当前页签内容 + 底部操作栏自动调整，失焦或再右键一次托盘图标收起），两个页签：

- **VPN**：当前状态与配置名、「连接/断开」、规则/全局/直连三种代理模式即切。选中的是 Risen OA 那条配置时，卡片下方直接列出 OA 账号；点一行就用默认浏览器登录，结果在面板内用一行短提示反馈（已登录 / 登录态未同步 / 未连接 VPN）。
- **休眠**：一键保持唤醒 / 停止，15 分钟 / 30 分钟 / 1 小时 / 不限四档时长；状态与主窗口「屏幕休眠」双向同步：主窗口里开的会话这里显示「剩余约 X 分钟 · 共 Y」并高亮对应档位，保持中也能直接点其它档位切换时长，停止后面板沿用该时长。复用系统页同一套命令与 composable，面板自己按 5 秒轮询、每次弹出 / 切回休眠页签立即补拉，不会出现主窗口在保持、面板还显示「未开启」。

面板底部固定一条操作栏：**显示主界面**（收起面板并唤出主窗口）和 **退出**（结束整个应用）。面板只做快速查看与动作；卸载、残留清理、规则编辑仍在主窗口。窗口位置以点击时的全局光标为锚点计算（托盘事件里的 rect 是窗口局部坐标，不能当屏幕坐标用）：面板在菜单栏图标下方 / 任务栏图标上方，水平居中于图标（像 Lemon 那样图标悬在面板上方中间），贴边时夹进显示器范围；macOS 全程用 AppKit 逻辑点（`NSEvent::mouseLocation` + `CGDisplayBounds` + `NSScreen` 菜单栏高度），因为 tao 的 cursor/monitor 接口在 Retina 缩放下把物理像素和逻辑点混算了。逻辑在 `lib.rs::panel_origin_at`，有 8 个单测（位置夹取、展开方向、切换页签变高时顶边/底边不动）。

### 剪贴板历史（macOS / Windows）

日常复制的代码片段、链接、命令，截图，甚至「文字 + 图片」的富文本选区，都会进本地加密历史：默认按 `⌘⇧V`（Windows 为 `Ctrl+Shift+V`）随时呼出选择面板，点文字条目就写回系统剪贴板，点缩略图看大图（不触发复制）；面板收起后焦点回到呼出前的 App（主窗口不会被一起带到前台），再手动 `⌘V` / `Ctrl+V` 粘贴。

- 采集由系统剪贴板的变化序列号驱动（macOS `NSPasteboard.changeCount`、Windows `GetClipboardSequenceNumber`；600ms 轮询，面板唤出时再强制补采一次），用 `arboard` 读 text / HTML / image，变了才读；启动时也把当前剪贴板收进来
- 历史落 SQLite（`clipboard_items` / `clipboard_attachments`）：文本与 HTML 是 SM4-CBC + HMAC-SM3 密文信封，图片是 WST1 密文文件，放在 `<data_dir>/clipboard-attachments/<id>.wst`，缩略图为 `<id>.thumb.wst`；库表里只有时间、类型、哈希等元信息
- HTML 里的 `data:image/...` 图片会被抽出来单独加密存，正文只留 `wsclip-img://<attachment_id>` 占位；回贴时还原成 data URI，尽量保留富文本。远程图片保留原 URL，不下载
- 不设条数上限，面板与管理页滚动懒加载（首屏 20 条）；搜索由后端解密文本 / HTML 后匹配，最多返回 100 条
- 按内容哈希去重：重复复制同一内容只会把记录置顶，不会新增；单条文本 ≤ 20 万字符、HTML ≤ 2MB、单图 ≤ 10MB、单条合计 ≤ 24MB，超限的复制直接跳过
- 面板是独立透明无边框窗口（`clipboard.html`，380×480），出现位置在鼠标附近、贴边时自动夹进屏幕；`⌘⇧V` 只负责打开 / 聚焦（300ms 去抖，连按不会收起来），失焦、`Esc` 或选中复制后收起。窗口不在启动时创建：主窗口就绪后预热，第一次按快捷键时通常已经在了，抢在预热前也会现场建
- 图文条目写回剪贴板时，除了 HTML + 纯文本，还会原样带上来源应用的富文本私有表示（例如钉钉的 `com.dingtalk.richTextAttributedString`）：在钉钉里复制图文再粘回钉钉，能一次贴出文字+图片；不认这些表示的应用（微信等）仍按 HTML / 纯文本得到文字，图片可用大图里的「复制图片」单独贴
- 面板右上角三个图标：刷新、置顶、关闭。点「置顶」后失焦、复制都不再收起面板（可以连续复制给不同窗口用），`Esc` 或 `×` 收起；收起 / 关闭后置顶自动失效，下次呼出要重新点
- 管理入口在「系统 → 剪贴板」页签：搜索、复制、删除单条、清空全部，图片可预览 / 复制单图 / 导出原图；删除与清空会级联删掉本地图片附件
- 图片展示走自定义协议 `wsclip://localhost/img?id=<id>&variant=thumb|full`（Windows 形态为 `http://wsclip.localhost/...`），读时解密并带 `Cache-Control: no-store`
- macOS 与 Windows 都启用；Linux 不启用（不采集、不注册热键、不建面板）
- 快捷键可在「系统 → 剪贴板」工具栏的齿轮里按组合键重新录制，默认 `CommandOrControl+Shift+V`；保存时后端先尝试注册，被别的应用占用会报错并保留原来的组合。也可以点「清空」（录制时按退格同样清空），清空后不注册任何全局快捷键，面板要改回组合才能再呼出。设置存在 `config.json` 的 `clipboard_shortcut`（空字符串 = 已清空），启动时按这个值注册或跳过

已知取舍：默认组合在应用运行期间是全局注册的，会接管 Chrome / 编辑器里同款「粘贴为纯文本」快捷键。若和你的习惯冲突，在「系统 → 剪贴板」齿轮里换一个即可（历史与面板逻辑不用动）。

### 局域网分享（LocalSend 风格）

同一局域网里、都开着本应用的设备会自动出现在左侧图标栏的「局域网分享」页（快捷键 `5`），选中对方就能把本机文件发过去；对方面板会弹出待接收卡片，点「接受」文件才落盘，点「拒绝」或 60 秒不处理就取消。

- 首次运行默认开启（可在顶部状态卡里关掉）：关闭后不组播、不监听端口；开启后同一局域网内 3 秒内互相可见（15 秒没有心跳视为离线，从列表移除）
- 排查日志（面板右上「日志」抽屉，也落在应用数据目录的 `lan_share.log`）：启动时一行「设备 ID」+ 一行「网卡」（每块网卡的 MAC 与 IPv4）、组播加入结果、发送 socket 数量；之后每分钟一行「发现状态」（发出 / 收到 / 无效 / 自己 / 最近来源）。日志停了＝发现线程死了，发出有、收到 0＝包出不去或没人回，不用抓包就能先分掉这两种情况
- 设备 ID 取主物理网卡 MAC（macOS 的「私有 Wi-Fi 地址」也算：它是本地管理位地址，不是虚拟网卡）。启动那一刻网络还没拿到 IP 时先沿用旧值并在日志里记一行，之后每 30 秒重试一次（换网时也会立刻重算）；形如 `02:00:00:00:00:00` 的占位 MAC 不当作身份，会被 UUID 顶掉
- 发现走 UDP 组播 `224.0.0.167:53417`；传输是内置的明文 HTTP 服务，**固定监听 TCP 53417**（不做端口回退），实际端口写进广播。端口刻意避开 LocalSend 的 53317（同机同时运行时互相抢端口）。固定端口是硬要求：回退会让同一版本在不同机器上用不同端口，互相发现不了；端口被占用时直接启动失败并提示，不会悄悄换端口。代价是同一台机器只能开一个实例（开发版与安装版不能同时运行）。换了端口后新旧版本的 LANLink 不再互相发现，需要一起升级
- 左侧设备列表分三段：聊过且在线（按最近聊天时间倒序）→ 只发现、没聊过（按首次发现时间正序，早发现的在上）→ 聊过但离线（按最近聊天时间倒序，沉底）。心跳不参与排序，设备不会因为每秒快照刷新而跳动
- 多网卡 / 开 VPN 时：announce 里带上本机全部 IPv4，收到的一方会挨个探测，把真正连得上的那个（常常是 VPN 地址）显示在卡片上并用它发送；announce 的出口网卡用 `IP_MULTICAST_IF` 显式指定，避免组播被 VPN 抢走路由后发不出物理网卡。另外始终保留一个走系统默认路由的发送 socket 兜底，防止虚拟网卡把定址 socket 全部带偏（`No route to host`）；`169.254.x` 链路本地地址（utun / VPN 隧道常见）不参与组播收发，否则会把组播成员关系整体搞坏
- 子网扫描兜底：除组播外，每 10 秒扫一次本机各 IPv4 所在的 /24 网段，直连 TCP 53417 的 `/info` 接口确认设备身份（LocalSend 在同款多虚拟网卡机器上就是靠这条仍能互相发现）。组播在 Parallels / VMware 虚拟网卡 + utun 隧道并存的机器上会整段失效（日志连续几分钟「收到 0 / 自己 0」），扫描不依赖组播，只要 TCP 可达就能发现并续命；扫描间隔小于 15 秒的离线阈值，扫到的设备不会闪掉
- 发送：一次可选多个文件，逐文件流式上传，面板按文件显示进度；接收方点「接受」后后端才生成与会话绑定的一次性上传 token，`upload` 校验 session / 文件 id / token 与登记大小
- 文件卡的「打开文件夹」直接在文件管理器里定位并选中该文件（macOS Finder / Windows 资源管理器），不是只打开目录；文件已被删除（清理过下载目录、手动删了）时退到最近存在的上级目录打开。这条和打包产物的「在 Finder / 资源管理器中显示」共用同一个命令 `reveal_path`，两处行为不会分叉
- 图片文件（png / jpg / jpeg / gif / webp / bmp）在本机还有文件时，文件卡顶部直接显示缩略图，点开是全窗口大图，Esc 或点遮罩关闭；发出的（本机源文件）和收到的（落盘结果）都能预览。文件被「删除附件」或手动删掉后自动退回普通文件卡的样式，不显示破图。预览由 `lan_share_image_preview` 读本机文件转 data URL，只认扩展名白名单、单张上限 20MB，超过或读不到就当普通文件处理，不阻塞聊天
- 已经发送成功的文件，如果本机源文件还在，文件卡会多一个「重发」按钮，点一下直接用同一路径再发一份，不用重新选文件；源文件已被删掉（清理过下载目录 / 删了暂存文件）时不显示这个按钮，避免点出必然失败的入口。判断走 `file_exists`（只查 metadata，不读内容）
- 接收目录默认就是系统「下载」目录（macOS `~/Downloads`，Windows `%USERPROFILE%\Downloads`），可在页顶状态卡里改（会做一次写探测）；重名文件自动加 ` (1)` 后缀，不覆盖已有文件；文件名只取 basename，路径分隔符 / `..` 会被清洗
- 页顶状态卡里可以直接改设备名（铅笔图标就地编辑）和接收目录；附近的设备以卡片网格展示（设备图标、在线状态、`IP:端口`、发送按钮）
- 只做本应用之间的互传：自定义协议，不与官方 LocalSend 互通；传输不加密，建议只在可信局域网使用
- macOS 首次使用会请求「本地网络」权限（`src-tauri/Info.plist` 里写了用途说明）；Windows 首次监听会弹防火墙放行提示，允许后即可被其他设备发现

### Risen OA（多账号登录）

Risen OA 的账号管理挂在 VPN 配置列表的第二层：server 为 `vpn.risencn.com:1218` 的那份配置下面固定展开账号行（不加标题、不支持折叠），不占右侧 VPN 详情；其它配置没有这一层，左侧工具栏也不再单独占一个 OA 页。账号区列出本机保存的多个 OA 账号（账号、备注、上次登录），支持添加 / 编辑 / 删除；没有账号时整块不显示，添加入口在配置行的编辑图标旁边（+）；密码只存后端加密文件，列表不回显。点某个账号的「登录」后：CAS 的 `usercode` 取 `/cas/doLogin` 返回的 `accounts[0].userCode`（缺失才回退登录名），中文名账号不会因登录名与账号编码不一致被退回登录页；Chrome 且 Risen OA 插件已加载时，ws-workbench 完整走 CAS + `loginV3`/`loginV4`（AES 加密、CAS 表单、跟随 302、`findCountById`、`/rsprj/api`），把 `/typt`、`/rsprj`、CAS 和全局 cookie 收集起来，通过一次性 `127.0.0.1` 服务交给插件，插件用 `chrome.cookies.set` 写入浏览器，然后落在 OA 首页。项目管理系统等子系统直接带登录态，不会再跳登录页；插件只收 cookie，不收账号密码。其它浏览器、或插件未加载时回退 ticket 方式，只把 `/typt` 的 ticket 交给浏览器，toast 明确提示「项目管理系统可能需要重新登录」。默认浏览器 macOS 从 LaunchServices 识别；Windows 默认浏览器识别待接（TODO），`default` 会回退 ticket。登录按钮是分体按钮：左半边默认浏览器，右半边菜单列出「默认浏览器」和探测到的浏览器（Chrome / Edge / Safari / Firefox / Arc / Brave），想指定浏览器就选菜单；即使一个具体浏览器都探测不到，默认浏览器仍然可用。不要求 VPN 已连接：公司内网直接登录，不在内网时由 CAS 请求报网络错误；密码错误、CAS 改版、浏览器拉起失败、插件写入失败都会在界面提示；日志只记阶段与错误，不记密码、ticket、cookie。

### 设置

顶部「检查更新」卡片只显示当前版本与最新版本（有更新时多一行高亮的「最新版本」和「发行说明」），**不显示下载进度条**：检查到新版本后应用直接后台预下载，进度只体现在标题栏（「正在下载 N%」→ 下载完成变「重启更新」），设置页只留一行轻量状态说明；下载完成后点「重启更新」直接安装，装完自动重启进入新版本，不需要二次点击；万一重启失败（例如被系统拦下），按钮会退化成「重启生效」可手动重试；下载中断后点「重试」会从断点续传（见 [自动更新](release.md)）。「发行说明」展示清单里的 notes 原文。没有更新时标题栏不显示版本号徽标和更新入口。

安装完成并重启后，主窗口会进入一次性的「本次更新」页：左侧 rail 不选中任何工具、项目树收起，右侧展示本次版本的更新说明（清单 notes，与仓库 `CHANGELOG.md` 同一套提交区间），点「开始使用」回项目页；每个版本只出现一次。

设置页卡片下面显示运行环境（操作系统、架构、可执行文件后缀、是否需要提权、配置文件位置、各网卡的 MAC 与全部 IP —— 多 IP 逐条列出），以及附件实际落盘位置（可直接打开目录）。

「资源」分区管理两条可下载组件：

- **DeepSeek 工作区插件**：查 Gitee / GitHub 的最新版本，下载 zip 安装到 DSH profile，装完提示重启 DeepSeek。
- **Risen OA 浏览器插件**：先探测本机浏览器（macOS 找 `/Applications`、`~/Applications` 下的 Google Chrome / Microsoft Edge，Windows 找 Program Files / Program Files (x86) / LocalAppData 下的 Chrome、Program Files 下的 Edge，另按卸载表 `DisplayIcon` / `InstallLocation` 加默认目录找 360 安全浏览器 `360se.exe`），并且要求 VPN 配置列表里存在 server 为 `vpn.risencn.com:1218` 的配置；没探测到浏览器、或既没添加这份 VPN 配置又没装过插件时整卡不显示（VPN 是否连接不影响）。已经装过插件的机器即使删掉 VPN 配置仍保留卡片，方便更新 / 卸载；卸载后且没有这份 VPN 配置才隐藏。点「安装」先下载 Gitee `risen-oa-chrome` 仓库 `dist` 分支的 `risen-oa-chrome.zip`（版本取 `build-info.txt`），解压到数据目录的 `browser-extensions/risen-oa-chrome/`（固定路径，浏览器记住的就是它），然后弹出「安装到浏览器」弹窗，不自动打开浏览器或目录：弹窗按本机探测结果逐行列出浏览器与各自的扩展页地址（Chrome 是 `chrome://extensions`，Edge 是 `edge://extensions/`，360 安全浏览器是 `se://extensions/`），点「打开扩展页」会自动复制插件目录路径，并聚焦对应浏览器打开扩展页：macOS 通过 AppleScript 在浏览器新标签打开 `chrome://extensions` / `edge://extensions`；Windows 通过 UI Automation / 键盘把地址填进 omnibox（Chromium 不允许外部直接打开内部 URL）；已经加载过插件的浏览器那一行不再显示地址，直接标「已安装」。用户按「开发者模式 → 加载已解压的扩展程序」选弹窗里的目录加载；macOS 弹窗提示可在访达中按 Command + Shift + G 粘贴路径直达目录，卡片描述行随之从「用于 Risen OA，在浏览器扩展页加载后生效」变成「已在 xxx 启用 更多…」，点「更多…」打开同一个安装/管理弹窗（目录、复制路径、打开目录、按浏览器打开扩展页、已安装状态）。应用只读扫描 profile 的 `Preferences` / `Secure Preferences`（Chrome 在 `%LOCALAPPDATA%\Google\Chrome\User Data`，Edge 在 `%LOCALAPPDATA%\Microsoft\Edge\User Data`，360 安全浏览器在安装目录下的 `User Data`，也兼容 `%APPDATA%\360se6\User Data`；`extensions.settings.*` 里 `location = 4`、路径规范化后等于托管目录、未被禁用），确认加载后提示「已安装到 <浏览器名>」并刷新状态；不管探测到几个浏览器，按钮都直接下载安装包（同一个解压目录，各浏览器共用），不再先弹浏览器菜单。检查更新与 DeepSeek 插件一致：进设置页静默查一次（5 分钟缓存），顶部「重新检测」强制刷新，有更新时显示「有更新」；更新替换托管目录后需在扩展页点「重新加载」生效。0.0.2 起插件新增 `cookies` 权限（登录 cookie 同步用）；从 0.0.1 升级的机器如果 Chrome 没有把新权限带进来，需要重启一次 Chrome，新安装不受影响。360 极速浏览器仍未支持。

「用编辑器打开项目」使用的应用查找优先级为专用路径 > 标准安装位置 > 记住的路径 > 内置资源 > PATH（Windows 上还有注册表，位置在标准安装位置之前）；VPN 连接器探测不走这条：macOS 与 Windows 都只认安装包内置副本，不向外找。其中「选择安装目录」入口在 macOS / Windows 上都不再提供。macOS 与 Linux 下分别检查 `/Applications`、Homebrew 前缀以及 PATH 里的 `/usr/bin`、`/usr/local/bin`（这是「打开方式」的应用定位，与 VPN 连接器无关）。

### 托盘

**左键单击**图标直接显示主界面（面板开着时先收起面板）；**右键单击**图标弹出快捷面板（VPN / 休眠两个页签，见上），面板底部固定「显示主界面 / 退出」两个入口。托盘不再挂原生右键菜单：面板本身就是原来的菜单入口，「检查更新」已经收进主窗口「设置」页的更新卡片。

点「退出」等于结束整个应用和它拉起的进程：先给 worker 写停止标记（`stop.flag`），然后主进程立刻退出，托盘和任务栏图标当场消失；worker 是独立进程，会自己杀掉 openconnect、还原路由和 DNS 后退出（见上面的 `main.pid` / 心跳兜底），因此不需要卡住界面等它收尾，也就不用承受「点了退出好几秒图标才消失」。唯一代价是：从解压目录直接运行便携版时，退出后立刻删目录可能会被 worker 短暂占用，等一两秒再删即可。关闭主窗口只是隐藏，应用继续在托盘里运行。

快捷面板是独立的透明无边框窗口：点面板外部（失焦）或再右键一次托盘图标收起，面板上没有关闭按钮，底部只有「显示主界面 / 退出」两个操作；窗口高度按「当前页签内容 + 底部操作栏」自适应，切换 VPN / 休眠会重新量一次，不会留固定高度那种底部空白。macOS 的透明窗口依赖 Tauri 的 `macos-private-api` feature（`Cargo.toml` + `tauri.conf.json` 的 `macOSPrivateApi`），**直装/DMG 渠道没问题，但用不了 Mac App Store**。

启动顺序也按「别让窗口先出来干等」来排：主窗口先以隐藏状态创建，前端首屏渲染完再调 `app_ready` 让它显示；托盘面板和剪贴板面板不在启动路径里创建，等主窗口就绪后 600ms 在主线程预热（真抢在预热前用，`ensure_*` 会现场建）。这样 Windows 冷启动时既不会出现还没画完就被系统标成「未响应」的白窗口，也少两个 WebView2 抢启动时间。兜底：前端 8 秒内没就绪也会把主窗口显示出来，不会只剩托盘图标。启动期间重复双击也不会再弹一个白窗口：单实例的第二份进程要等首屏就绪后才去激活已有窗口。

macOS 的应用菜单做了汉化，点 Dock 图标会把窗口重新显示出来。

## 日志

不做全局日志页：哪个模块产生日志，就显示在哪个模块里。VPN 的连接 / 分流日志在「代理」页右侧抽屉（含清空）；项目打包的进度与结果（含错误明细）在「项目」页底部。这样出问题时看到的内容和操作上下文绑在一起，也不用再维护一份全局日志缓冲。
