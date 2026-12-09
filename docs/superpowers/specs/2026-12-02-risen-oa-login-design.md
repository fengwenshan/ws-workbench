# Risen OA 多账号登录设计

日期：2026-12-02
状态：已实现（Chrome + 插件完整 cookie 同步已真机验证；其它浏览器回退 ticket）
关联：`docs/superpowers/plans/2026-12-02-risen-oa-login.md`

## 1. 背景

员工进 Risen OA 要先过 CAS 登录。现有 `risen-app-tools`（Electron）把账号密码保存在本地
SQLite，由本地 Node 代理按 CAS 流程登录并把 cookie 留在代理里，供它自己的接口调用。
ws-workbench 需要的是：把 Risen OA 多账号登录挂在 VPN 配置里——选中 server 为
`vpn.risencn.com:1218` 的那份配置时，详情页出现账号区，选一个点登录，
**在外部浏览器里直接是已登录的 OA**。不要求 VPN 已连接（公司内网可直接登录）。

用户确认的入口与落地页：

- 登录页：`https://cas.risencn.com:9501/cas/login?service=https%3A%2F%2Foa.risencn.com%3A9508%2Ftypt%2Fapi%2Frisen%2Fhome%2Findex.do`
- 成功后的页面：`https://oa.risencn.com:9508/typt/api/risen/home/index.do`

关键约束：应用自己拿到 cookie 不等于浏览器已登录。CAS 的 service ticket 是一次性的，
应用可以只登录到「拿到 ticket」为止，把带 ticket 的 URL 交给浏览器，浏览器自己完成
SSO 并写 HttpOnly cookie。这是**回退路径**；Chrome + Risen OA 插件可用时走 §7 的完整
cookie 同步，项目管理系统等子系统才不会再跳登录页。

## 2. 目标 / 非目标

目标：

- 只有 `vpn.risencn.com:1218` 这份 VPN 配置的详情页出现 Risen OA 账号区（添加 / 编辑 / 删除 / 登录）；不单独占左侧工具栏。
- 账号可添加 / 编辑 / 删除；密码加密落盘，列表接口不返回密码。
- 选账号点「登录」：Chrome + 插件可用时完整登录并同步全部 cookie（§7）；否则回退到
  CAS ticket 方式。成功后刷新该账号的「上次登录」时间。
- 登录按钮是分体按钮：左半边用系统默认浏览器打开，右半边菜单选探测到的浏览器；探测不到具体浏览器时默认浏览器仍可用。
- 失败可见：账号密码错误、CAS 不可达（VPN 未连）、CAS 页面结构变化、浏览器打开失败。

非目标：

- 不在工作台内置 WebView 打开 OA（插件不生效；用户已选外部 Chrome）。
- 不在应用里保存 OA cookie 或调用 OA 业务接口。
- 不支持 360 的登录唤起（360 的浏览器探测下一期和插件一起做；ticket 方案本身与浏览器无关，
  加 360 只需在 `browser_ext` 增加探测和打开）。
- 不做自动登录/记住上次账号的静默登录。

## 3. 回退登录流程（ticket）

```text
用户点账号「登录」
  ├─ 后端读账号（解密），不把密码返回前端
  ├─ POST https://cas.risencn.com:9501/cas/doLogin
  │    form: username=<AES-192-ECB 密文>&password=<AES-192-ECB 密文>
  │    200 + {"error":"用户名或者密码错误"} → 直接返回错误
  ├─ GET  /cas/login?service=<OA_SERVICE>（cookie jar 保存 JSESSIONID）
  │    解析隐藏字段 lt / execution / locale / _eventId
  ├─ POST /cas/login?service=<OA_SERVICE>
  │    form: 隐藏字段 + usercode=<doLogin 返回的 accounts[0].userCode，缺失时回退登录名>
  │          username=<AES 密文> + password=<AES 密文> + _eventId=submit
  │    302 Location 必须含 ticket=ST-...，且 host 是 oa.risencn.com
  └─ 立刻用浏览器打开 Location（浏览器兑换 ticket、写 cookie、进 OA 首页）
```

要点：

- 应用**不跟随**最后的 302，否则 ticket 会被应用消费掉，浏览器就没得兑换了。
- `doLogin` 预检只是为了把「用户名或者密码错误」翻译成可读错误；真正的登录在表单 POST。
- AES：`AES-192-ECB / PKCS7 / base64`，key 是 OA 客户端里硬编码的
  `杭州瑞成信息技术`（24 字节 UTF-8），与现有 Node 客户端保持一致。已用
  `mib5ucBofSr6OhTiH4NGXw==`（明文 `testuser`）对齐 CryptoJS/OpenSSL 结果。
- CAS 证书链正常（实测 `https://cas.risencn.com:9501/cas/login` 校验通过），不关 TLS 校验。
- CAS 的 `usercode` 必须用 `/cas/doLogin` 返回的 `accounts[0].userCode`。中文名登录时
  登录名和账号编码不同；直接用登录名提交会拿到 200 登录页而不是 ticket（郑柳青账号实测）。
  `userCode` 缺失时才回退到登录名。
- service 固定为用户确认的 `/typt/api/risen/home/index.do`；`Location` 里的 ticket URL
  直接打开，浏览器落地就是 OA 首页。

## 4. 账号存储

- 文件：`<data_dir>/oa-accounts.json`，整份用 `crypto::encrypt_str` 的 `v1.` 信封加密；
  原子写（`.tmp-<pid>` → rename），Unix 下 `0600`。
- 结构：

```json
{"version":1,"accounts":[{"id":"...","username":"...","password":"...","label":"","last_login_at":null}]}
```

- 前端只能拿到 `OaAccountPublic { id, username, label, last_login_at }`；密码只在后端登录时使用。
- 账号用户名唯一（忽略首尾空白，区分大小写与 OA 一致）；编辑时密码留空表示不修改。
- 文件损坏/主密钥变化时返回明确错误，不静默清空，避免误删账号。

## 5. 后端

### 5.1 模块

- `src-tauri/src/oa/mod.rs`：门面。
- `src-tauri/src/oa/accounts.rs`：账号读写、校验、合并、加密落盘。
- `src-tauri/src/oa/login.rs`：AES、CAS 表单解析、`checkLogin`、拿 ticket；纯逻辑可单测。
- `src-tauri/src/commands/oa.rs`：命令层。
- `src-tauri/src/software/`：本机软件探测，`editors()` 给打开方式、`browsers()` 给登录/扩展；
  macOS / Windows 各自实现路径、图标与 `.cmd` 解析。
- `src-tauri/src/browser_ext/`：按浏览器打开地址（`open_url`）与 Chrome profile 加载检测；
  浏览器列表本身来自 `software::browsers()`。

### 5.2 命令

| 命令 | 说明 |
| --- | --- |
| `oa_accounts()` | 账号列表（无密码） |
| `oa_account_save(input)` | 新增（无 id）或编辑（有 id）；返回最新列表 |
| `oa_account_delete(id)` | 删除；返回最新列表 |
| `oa_login(account_id, browser_id)` | Chrome + 插件可用时完整登录并同步 cookie；否则回退 ticket；`browser_id = "default"` 先解析系统默认浏览器（macOS LaunchServices；Windows 待接），否则按探测结果；返回 `{browser, opened, open_error, mode, synced, sync_error}` |

`oa_login` 是 async；请求失败/超时/证书错误都带上下文。成功后在打开浏览器之后更新
`last_login_at`（不阻塞打开）。

### 5.3 HTTP 客户端

`reqwest`（已有依赖，新增 `cookies` 特性）：
`cookie_store(true)`、`redirect(Policy::none())`、30 秒超时、Chrome UA。
构建前调用 `updates::ensure_crypto_provider()`（rustls ring provider）。

## 6. 前端

### 6.1 入口

- 不再有独立的 OA 工具栏 / 页面（`AppView` 不加 `'oa'`）。
- `VpnPanel` 在左侧配置列表里，给 server 为 `vpn.risencn.com:1218` 的那份配置追加强制展开的二级列表
  `<OaAccounts />`（没有展开/收起控件）；不占右侧详情，其它 VPN 配置没有这一层。
- 不要求 VPN 已连接：在公司内网直接登录；不在内网且未连 VPN 时由 CAS 请求返回网络错误，
  提示「先连接 VPN 后重试」。登录不会自动拨 VPN。
- 没有 `vpn.risencn.com:1218` 配置时，VPN 列表里没有这一项，OA 账号区自然不出现；
  添加配置后立即出现，不需要连接。

### 6.2 账号区（`src/components/oa/OaAccounts.vue`）

- 二级列表不加标题，账号行直接排在配置下面；没有账号时整块不显示，「添加 OA 账号」入口在配置行的编辑图标旁（+）。
- 账号行：首字母头像、账号（完整账号和上次登录放在 tooltip）、[登录]（默认浏览器）、
  「⋯」菜单（用其他浏览器登录 / 编辑 / 删除）。
- 空态：还没有账号，提示添加。
- 登录：分体按钮（antd `Dropdown.Button`）——主按钮用系统默认浏览器，右侧箭头菜单列出
  「默认浏览器」+ 探测到的浏览器（带图标）。默认浏览器始终可用；登录中该行按钮 loading；
  成功 toast「已在 <浏览器> 打开 Risen OA」；`opened=false` 时 toast 警告原因。
- 添加/编辑弹窗：账号、密码（编辑态留空不修改）、备注；提交后刷新列表，错误留在弹窗里。
- 删除二次确认。

### 6.3 API

`src/api/oa.ts`：`OaAccount`、`OaAccountInput`、`OaLoginResult`、`listOaAccounts`、
`saveOaAccount`、`deleteOaAccount`、`loginOa`。

## 7. 安全

- 密码只存在加密文件和后端内存；前端列表、日志、错误文本里都不出现。
- 不记录 ticket URL、CAS 表单字段、cookie；只记录 HTTP 状态与阶段名。
- ticket 只交给浏览器，不落盘、不回传前端。
- 完整登录收集的 cookie 只在内存里经一次性 loopback 交给扩展，不落盘、不写日志；扩展只收
  cookie，不收账号密码。
- 校验 ticket URL 的 host 必须是 `oa.risencn.com`，避免把 CAS 返回的任意地址当命令打开。
- 账号文件是用户隐私数据，必须走 `crypto::encrypt_str` 信封；不走明文、不走插件存储。
- 登录失败不做自动重试，避免触发 CAS 风控；用户点一次登录只发一次 `doLogin` + 一次表单 POST。

## 8. 错误处理

| 场景 | 行为 |
| --- | --- |
| VPN 未连 / CAS 不可达 | 「连接 CAS 失败，请先连接 VPN 或检查网络」 |
| 账号密码错误 | 直接返回 CAS 的「用户名或者密码错误」 |
| CAS 登录页缺 `execution` | 「CAS 登录页结构变化，暂时无法登录」 |
| 登录后没有 302 / 没有 ticket | 「CAS 没有返回 ticket，登录未完成」 |
| 浏览器打开失败 | 返回 `open_error`，界面警告；账号已登录但需手动重试 |
| 账号文件损坏 | 列表报错，不覆盖文件；可重试 |

## 9. 测试与验收

单测：

- AES 向量：`testuser` → `mib5ucBofSr6OhTiH4NGXw==`（与 CryptoJS/OpenSSL 对齐）。
- 隐藏字段解析：`<input>` 属性顺序、单双引号、空 value 跳过。
- ticket 提取：绝对 / 相对 Location、缺 ticket、host 不是 `oa.risencn.com` 拒绝。
- 账号合并：新增、重名拒绝、编辑留空不改密码、删除。
- 本地 mock CAS：`doLogin` → 登录页隐藏字段 → 表单 POST（带 CAS cookie）→ 302 ticket 的完整链路。

真机 / 集成：

- `#[ignore]` 的 CAS 可达性测试：GET 登录页 200 且能解析出 `execution`（需 VPN）。
- macOS 实机：添加账号 → 点登录 → Chrome 打开 OA 首页且已登录 → 账号显示上次登录时间。
- 密码错误、断 VPN 两条失败路径各走一次。
- `pnpm build`、`cargo test --lib` 绿。

## 10. 风险与后续

1. ticket 兑换后是否能直接进 OA 主界面，需用真实账号实测；用户已确认 service 与落地页就是
   `/typt/api/risen/home/index.do`，风险较低。若浏览器落在 CAS 登录页，说明 ticket 被绑定到
   别的会话，需要改为「扩展写 cookie」方案（要插件源码与 `cookies` 权限）。
2. CAS 页面字段（`lt` / `execution`）是服务端实现细节，改版需要同步解析。
3. 账号密码加密 key 来自 OA 客户端且公开在 `risen-app-tools`，不是本应用新增的泄密点；
   但不要把这段逻辑外传或写进日志。
4. 360 浏览器下一期接入 `browser_ext`；ticket 方案与浏览器无关，只需补探测与打开。
5. 自动登录/静默续期不做；每次点登录都重新走 CAS。

## 11. 完整 cookie 同步（Chrome + Risen OA 插件）

> 2026-12-02 追加。§3 的 ticket 流程保留为回退路径；Chrome 且插件已加载时走本节。

### 11.1 问题

只把 `/typt` 的 service ticket 交给浏览器时，浏览器只有 `/typt` 的 cookie。项目管理系统
（`/rsprj`）和 CAS 全局会话的 cookie 是 Node 登录流程里的 `loginV3` / `loginV4` 两段
302 交换建立的，只存在于应用的 HTTP jar 里；点项目管理系统会因缺 `/rsprj` 会话被 CAS
重定向回登录页。

### 11.2 流程

```text
用户点登录
  ├─ 解析浏览器：default → 系统默认（macOS LaunchServices）
  ├─ Chrome 且插件已加载 → 完整登录
  │    ├─ check_login + GET/POST /cas/login → 302 ticket
  │    ├─ 跟随 ticket → /typt，解析 data:{uuid:"..."}
  │    ├─ GET oa:90 /risen/email/account/findCountById.do?uuid=...
  │    ├─ GET /rsprj/api
  │    ├─ jar 导出所有 cookie（域/路径/secure/httpOnly/expiry/sameSite）
  │    ├─ 启动 127.0.0.1 随机端口的一次性服务（uuid token，15 秒退出）
  │    ├─ 打开 chrome-extension://<id>/tabs/bridge.html?port&token&target
  │    ├─ 扩展取 cookie，逐条 chrome.cookies.set，POST /done
  │    └─ 扩展 window.location.replace(OA_SERVICE)
  └─ 其它浏览器 / 插件未加载 → §3 ticket 回退
```

### 11.3 扩展边界

- 扩展只新增一个 `tabs/bridge.tsx` 页面和 `cookies` 权限；
- 扩展不接收账号密码，不包含 CAS / AES / `loginV3` / `loginV4` 代码；
- 目标地址只允许 `https://oa.risencn.com:9508/`，防止被当成任意跳转器；
- 写失败时 `POST /failed?error=...`，应用把原因带回前端。

### 11.4 安全

- 只监听 `127.0.0.1`，随机端口，token 一次性、15 秒后服务退出；
- cookie 只在内存，不落盘、不写日志；应用日志只记条数与阶段；
- 扩展 ID 由托管目录绝对路径的 SHA-256 前 16 字节映射 a-p 得到（Chrome 未打包扩展规则）；路径按字节参与哈希的形态随平台不同——**Windows 是 UTF-16LE，POSIX 是 UTF-8**（Chrome 的 `FilePath::value()` 就是 UTF-16 / UTF-8），实现在 `oa/id/{mod,macos,windows}.rs`；
- 账号密码仍只在 Rust 应用里使用；扩展解包只能看到 `chrome.cookies.set`。

### 11.5 回退与限制

- 非 Chrome、插件未加载、插件 0.0.1（无 bridge 页）→ ticket 回退，toast 明确提示项目管理系统可能需重新登录；
- 0.0.2 新增 `cookies` 权限；从 0.0.1 升级的机器如果 Chrome 未应用新权限，需要重启 Chrome；
- Windows 的扩展 ID 已实机核对（2026-12-09：本机 Chrome `Secure Preferences` 里 2 条未打包扩展 ID 与 `oa/id` 计算结果全部一致；真实 bridge + Chrome 打开扩展页能收到 `/cookies`、`/done`），整条点击登录仍待中完整性安装版实机验证（`TODO(platform-verify:windows)`）；默认浏览器识别已实现（2026-12-08：`UserChoice` ProgId → open command → `is_default`，Windows 实机验证通过）。

### 11.6 验证

- `cargo test --lib`：cookie jar、扩展 ID、uuid 解析、mock CAS ticket 全绿；
- macOS 实机：默认 Chrome + 0.0.2 插件 → 点登录 → 日志 `cookie 收集完成: 7 条`、`cookie 同步: 成功`；
  浏览器落在 OA 首页；直接打开 `/rsprj/web/` 得到「瑞成项目管理平台」而不是 CAS 登录页。
- 失败路径：插件未加载 / 旧版插件 → 回退 ticket，toast 提示。
