# Risen OA 多账号登录 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [x]`) syntax for tracking.

**Goal:** 左侧新增「Risen OA」，右侧多账号列表；选账号一键走 CAS 拿 service ticket，在外部浏览器打开已登录的 OA。

**Architecture:** 新增 `oa` 模块（账号加密存储 + CAS 登录），命令归 `commands/oa.rs`；前端新增 `OaPanel` 与工具栏入口；登录只负责拿 ticket，浏览器兑换 ticket 并持有 cookie。

**Tech Stack:** Rust（reqwest + cookies、aes、serde）、Vue 3 + TypeScript + ant-design-vue 4。

---

## Task 1: CAS 登录纯逻辑

**Files:**
- Create: `src-tauri/src/oa/login.rs`（先写 `#[cfg(test)]`）
- Modify: `src-tauri/src/lib.rs`（`mod oa;`）
- Modify: `src-tauri/src/updates.rs`（`ensure_crypto_provider` 改 `pub(crate)`）
- Modify: `src-tauri/Cargo.toml` / `Cargo.lock`（`reqwest` 加 `cookies`、`aes`）

- [x] 写失败测试：
  - `encrypt_credential("testuser") == "mib5ucBofSr6OhTiH4NGXw=="`（AES-192-ECB/PKCS7/base64，key 为 `杭州瑞成信息技术` 的 UTF-8）。
  - `parse_hidden_fields` 支持属性换序、单/双引号、空 value 跳过。
  - `ticket_from_location`: 绝对 / 相对、缺 ticket、host 非 `oa.risencn.com` 拒绝。
- [x] 实现 `encrypt_credential`、`parse_hidden_fields`、`ticket_from_location`。
- [x] `cargo test --lib oa::` 绿。

## Task 2: CAS 请求流程

**Files:**
- Modify: `src-tauri/src/oa/login.rs`

- [x] 常量：`CAS_BASE = https://cas.risencn.com:9501`、`OA_SERVICE = https://oa.risencn.com:9508/typt/api/risen/home/index.do`。
- [x] `async fn login_ticket(username, password) -> Result<String, String>`：
  - `reqwest::Client`：`cookie_store(true)`、`redirect(Policy::none())`、30s、Chrome UA；构建前 `ensure_crypto_provider`。
  - `POST /cas/doLogin`：AES 账号密码；`error` 非空直接返回。
  - `GET /cas/login?service=...`：解析隐藏字段，缺 `execution` 报结构变化。
  - `POST /cas/login?service=...`：隐藏字段 + `usercode` 明文 + `username`/`password` 密文 + `_eventId=submit`。
  - 3xx 取 `Location`，校验含 `ticket=ST-` 且 host 正确；200 返回「账号或密码错误」。
- [x] 错误文本带阶段（连接 CAS / 登录页 / 提交登录 / ticket）。
- [x] `#[ignore]` 真机测试：GET 登录页 200 且能解析出 `execution`（需 VPN）；手动跑通。

## Task 3: 账号存储与命令

**Files:**
- Create: `src-tauri/src/oa/accounts.rs`、`src-tauri/src/oa/mod.rs`
- Create: `src-tauri/src/commands/oa.rs`
- Modify: `src-tauri/src/commands/mod.rs`、`src-tauri/src/lib.rs`

- [x] 模型：`OaAccount`（含 password）、`OaAccountPublic`、`OaAccountInput`、`OaLoginResult`。
- [x] 存储：`<data_dir>/oa-accounts.json`，`crypto::encrypt_str` / `decrypt_str`，原子写，Unix `0600`。
- [x] 校验：账号/密码非空、用户名唯一、编辑留空不改密码；损坏文件报错不清空。
- [x] 命令：`oa_accounts`、`oa_account_save`、`oa_account_delete`、`oa_login`；注册。
- [x] `oa_login`：读账号 → `login_ticket().await` → 更新 `last_login_at` → `browser_ext::open_url`；返回 `opened` / `open_error`。
- [x] `browser_ext::open_url(browser_id, url)`：macOS / Windows 平台实现，`open_extensions` 改为复用它。
- [x] 单测：新增/重名/编辑/删除/密码不泄漏；`cargo test --lib` 绿。

## Task 4: VPN 详情内的账号区

**Files:**
- Create: `src/api/oa.ts`
- Create: `src/components/oa/OaAccounts.vue`、`src/components/oa/OaAccountModal.vue`
- Modify: `src/components/vpn/VpnPanel.vue`（在 `server == vpn.risencn.com:1218` 的配置项下渲染二级列表）

- [x] `api/oa.ts`：列表 / 保存 / 删除 / 登录，类型与后端字段对齐。
- [x] `OaAccounts`：标题 + 添加账号、账号卡片网格、空态、登录（默认浏览器 + 浏览器菜单）、编辑、删除、上次登录、错误提示；添加按钮用普通按钮（VPN 页已有连接主按钮）。
- [x] `OaAccountModal`：账号 / 密码 / 备注；编辑留空不改密码；提交错误留在弹窗。
- [x] `VpnPanel`：在左侧配置列表里，给 `server == vpn.risencn.com:1218` 的配置追加强制展开的账号行（没有标题、没有折叠）；没有账号时整块隐藏，添加入口在配置行的编辑图标旁；不占右侧详情，不要求 VPN 已连接。
- [x] `pnpm build` 绿。

## Task 5: 文档与验收

- [x] `docs/features.md` 新增 Risen OA 小节；`docs/data.md` 记录 `oa-accounts.json` 加密存储。
- [x] `pnpm build`、`cargo test --lib` 绿。
- [ ] macOS 实机：添加账号 → 登录 → Chrome 落在 OA 首页且已登录 → 上次登录刷新。
- [x] 失败路径：错误密码（实机验证「用户名或者密码错误」）；断开 VPN / 浏览器打开失败待补测。

## Task 6: Chrome 完整 cookie 同步

- [x] `oa/cookies.rs`：`CapturingJar` 实现 reqwest CookieStore，`snapshot()` 导出域/路径/属性；单测覆盖 host-only / Domain / SameSite / path 匹配。
- [x] `oa/login.rs`：完整 CAS → ticket → uuid → `loginV3`（oa:90）→ `loginV4`（`/rsprj/api`），共 7 条 cookie；保留 ticket 回退。
- [x] `oa/bridge.rs`：127.0.0.1 随机端口 + 一次性 token 服务，`/cookies` 下发、`/done` / `/failed` 确认；扩展 ID 按路径 SHA-256 计算。
- [x] `commands/oa.rs`：Chrome + 插件已加载走 cookie 同步；其它回退 ticket；`mode / synced / sync_error` 返回前端。
- [x] `software/macos.rs`：从 LaunchServices 识别默认浏览器，`default` 能解析到 Chrome。
- [x] `software/windows.rs`：从 `UrlAssociations\<scheme>\UserChoice` 的 ProgId 反查 open command，
  默认浏览器已映射到 `is_default`（2026-12-08 Windows 实机：Chrome 被标记，实机自检用例全绿）。
- [x] 扩展 `risen-oa-chrome`：`cookies` 权限 + `127.0.0.1` host 权限 + `tabs/bridge.tsx`；版本 0.0.2。
- [x] 实机：默认 Chrome + 0.0.2 插件 → 登录日志 `cookie 收集完成: 7 条`、`cookie 同步: 成功`；OA 首页打开；`/rsprj/web/` 显示「瑞成项目管理平台」。
- [x] `pnpm build`、`cargo test --lib` 绿。
- [x] Windows 扩展 ID：Chrome 按路径 **UTF-16LE** 字节算 ID（macOS 是 UTF-8），拆到 `oa/id/{mod,macos,windows}.rs`；按本机 Chrome `Secure Preferences` 的 2 条未打包扩展交叉核对全一致（2026-12-09）。
- [ ] Windows：整条点击登录实机验证（`commands/oa.rs` 的 `TODO(platform-verify:windows)`）。cookie 桥握手已在实机跑通（`cargo test --lib -- --ignored oa::bridge` → `/cookies`、`/done`、扩展确认成功），剩下带真实账号走一遍中完整性安装版。
