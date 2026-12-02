# Risen OA 浏览器插件资源卡 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [x]`) syntax for tracking.

**Goal:** 在「设置 → 资源」里把 Chrome 插件占位换成真实资源：探测浏览器、下载 / 更新 Risen OA 插件、引导加载，并在确认浏览器已加载后提示安装成功。

**Architecture:** 新增 `browser_ext` 模块（common 共享逻辑 + macOS / Windows 平台实现），负责远端版本、下载解压、托管目录、浏览器探测与 Chrome profile 加载检测；命令归 `commands/resources.rs`，前端在 `ResourcePanel` 里做浏览器选择、引导弹窗与加载轮询。

**Tech Stack:** Rust（Tauri 2、serde、zip、系统 curl）、Vue 3 + TypeScript + ant-design-vue 4。

---

## 文件结构

- Create `src-tauri/src/browser_ext/mod.rs`：门面，平台分派。
- Create `src-tauri/src/browser_ext/common.rs`：build-info / 下载 / zip 校验 / 托管目录 / 加载检测 / 浏览器缓存。
- Create `src-tauri/src/browser_ext/macos.rs`：Chrome 探测、图标、打开扩展页、profile 根目录、加载检测。
- Create `src-tauri/src/browser_ext/windows.rs`：同上（Windows 路径）。
- Modify `src-tauri/src/commands/resources.rs`：扩展资源行、命令、`ResourceStatus` 字段。
- Modify `src-tauri/src/lib.rs`：`mod browser_ext;` + 命令注册。
- Modify `src-tauri/src/commands/mod.rs`：`resources` 改 `pub(crate)` 供版本比较复用。
- Modify `src/api/system.ts`：`BrowserInfo`、`ResourceStatus` 新字段、四个命令封装。
- Create `src/components/settings/ChromeExtensionGuide.vue`：加载引导弹窗。
- Modify `src/components/settings/ResourcePanel.vue`：探测、选择器、安装 / 更新 / 卸载、轮询。
- Modify `docs/features.md`：设置 → 资源小节。

## Task 1: browser_ext 共享层

**Files:**
- Create: `src-tauri/src/browser_ext/common.rs`
- Test: 同文件 `#[cfg(test)]`

- [x] 写失败测试：`parse_build_info`（正常 / 缩进 / 缺 version）、`is_safe_entry`（`../x`、`/x`、`C:/x`、`a\\b`、`a//b`、正常）、`install_zip`（合法包、缺 manifest、mv3=2、版本不一致、越界条目）、更新替换、卸载、图标、`profile_contains_path`（命中 / 路径不同 / location=5 / disable_reasons 非空 / 大小写不敏感）。
- [x] 定义常量与模型：

```rust
pub const EXT_ID: &str = "risen-oa-chrome";
pub const ZIP_NAME: &str = "risen-oa-chrome.zip";
pub struct BrowserInfo { pub id: String, pub name: String, pub icon: Option<String>, pub loaded: bool, pub program: PathBuf }
pub struct ExtensionStatus { installed, loaded_in, installed_version, latest_version, update_available, error, install_path, icon }
```

- [x] 实现 `remote(force) -> Result<RemoteExtension, String>`：`build-info.txt` 解析 version，`zip_url` 固定；`WS_EXT_GITEE_WEB/REPO/BRANCH` 覆盖；5 分钟缓存；`curl -sSfL --max-time 8`。
- [x] 实现 `download_zip`：`curl -sSfL --max-time 120 --max-filesize 67108864`，错误带 stderr 摘要。
- [x] 实现 `extract_zip`：条目名校验、符号链接拒绝、512 文件 / 64 MiB / 32 MiB 上限、逐文件写入。
- [x] 实现 `install_zip`：staging → manifest 校验（mv3、name、version 与远端一致）→ old 改名 → staging 改名 → 删 old；失败回滚。
- [x] 实现 `uninstall`、`local_version`、`icon_data_url`、`managed_dir`、`status`。
- [x] 实现 `profile_contains_path(roots, managed, case_insensitive)`：遍历 profile 子目录的 `Preferences` / `Secure Preferences`，解析 `extensions.settings.*`，`location == 4`、`disable_reasons` 为空、`path` 规范化后相等。
- [x] `cargo test --lib browser_ext` 绿。

## Task 2: 平台层

**Files:**
- Create: `src-tauri/src/browser_ext/mod.rs`、`macos.rs`、`windows.rs`
- Modify: `src-tauri/src/commands/mod.rs`（`pub(crate) mod resources;`）
- Modify: `src-tauri/src/lib.rs`（`mod browser_ext;`）

- [x] `macos.rs`：`detect() -> Vec<BrowserInfo>` 找 `/Applications/Google Chrome.app`、`~/Applications/...`；图标用 `crate::commands::openwith::mac_icon`；`program = Contents/MacOS/Google Chrome`；`open_extensions` spawn `chrome://extensions`；`chrome_profile_roots() -> ~/Library/Application Support/Google/Chrome`；`is_loaded` 走 common。
- [x] `windows.rs`：同上，Chrome 路径 `%ProgramFiles%` / `%ProgramFiles(x86)%` / `%LOCALAPPDATA%`；图标用 `windows_icons`；`User Data` profile 根；大小写不敏感。
- [x] `mod.rs`：`detect_browsers(force)`（缓存 + 强制重扫）、`open_extensions(id)`、`is_loaded(id, managed)`、重新导出 `common` 的模型 / 状态函数。
- [x] 非 macOS / Windows `compile_error!`。
- [x] `cargo test --lib` 绿（本机只编 macOS 分支）。

## Task 3: 命令与资源行

**Files:**
- Modify: `src-tauri/src/commands/resources.rs`
- Modify: `src-tauri/src/lib.rs`

- [x] `ResourceStatus` 加 `install_path` / `icon` / `loaded_in`，DSH 行填 `None` / `Vec::new()`。
- [x] `resource_list(app, force)`：探测浏览器；空则不加扩展行；扩展行状态来自 `browser_ext::status`；note 规则（已加载 / 更新）。
- [x] `browser_extension_install(app, browser_id)`：找浏览器 → `ensure_latest` → 返回 `BrowserInstallResult`；不自动打开浏览器或目录，由前端弹窗引导。
- [x] `browser_extension_update(app)`：只确保最新，不开浏览器。
- [x] `browser_extension_loaded(app, browser_id)`：托管目录存在时 `is_loaded`。
- [x] `open_browser_extensions(browser_id)`。
- [x] `list_browsers(force)`。
- [x] `resource_install` 对扩展 id 返回「请选择浏览器安装」；`resource_uninstall` 删托管目录。
- [x] 注册全部新命令；`cargo test --lib` + `pnpm build` 绿。

## Task 4: 前端 API 与引导弹窗

**Files:**
- Modify: `src/api/system.ts`
- Create: `src/components/settings/ChromeExtensionGuide.vue`

- [x] `ResourceStatus` 加 `install_path: string | null`、`icon: string | null`、`loaded_in: string[]`。
- [x] 加 `BrowserInfo`、`BrowserInstallResult`、`listBrowsers`、`browserExtensionInstall`、`browserExtensionUpdate`、`browserExtensionLoaded`、`openBrowserExtensions`。
- [x] `ChromeExtensionGuide.vue`：Modal、`browser` / `path` / `waiting` / `loaded` props；Chrome 四步；`.mono` 路径 + 复制；[打开插件目录]（`openDir`）、[打开扩展页]（`openBrowserExtensions`）；等待 / 已加载状态。

## Task 5: ResourcePanel 安装流程

**Files:**
- Modify: `src/components/settings/ResourcePanel.vue`

- [x] 挂载时 `listBrowsers()`；扩展行的目标 = 未加载的浏览器。
- [x] 目标 0 → 提示；1 → 直接 `installTo`；>1 → antd `Dropdown` 菜单（图标 + 名称）。
- [x] `installTo`：`browserExtensionInstall` → 刷新列表 → 打开引导弹窗 → 每 2 秒轮询 `browserExtensionLoaded`（上限 3 分钟）。
- [x] 检测到 → `message.success('已安装到 <浏览器>')`、关弹窗、刷新；关闭弹窗 / 卸载时停止轮询。
- [x] 状态文案：有更新 / 已安装（loaded_in 非空）/ 已下载 / 未安装；版本行沿用；CSS 类改 `res-icon-chrome-extension`。
- [x] 更新按钮调 `browserExtensionUpdate` 并提示「重新加载」；卸载确认要求先在浏览器移除。
- [x] `pnpm build` 绿。

## Task 6: 文档与验收

- [ ] `docs/features.md`「设置」下补「资源」小节。
- [ ] `pnpm build`、`cd src-tauri && cargo test --lib` 绿。
- [ ] 重启应用，macOS 实机走完整链路：卡片出现 → 安装 → Chrome 扩展页 / 目录打开 → 加载已解压 → 自动提示 → 状态变「已安装」→ 更新后重新加载。
- [ ] Windows Chrome 的探测 / 打开 / 加载检测标 `TODO(platform-verify:windows)`；360 记入下一期。
- [x] 2026-12-02 补 360 安全浏览器（`se://extensions/`）与 Edge（`edge://extensions/`）：探测、扩展页、
  profile 加载检测都已接上，Windows 实机走查见 `TODO(platform-verify:windows)`；360 极速仍未做。
