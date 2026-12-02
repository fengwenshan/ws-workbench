//! 浏览器插件：浏览器探测、扩展页拉起、Chromium 加载检测。
//!
//! 平台代码按 `vpn/platform` 的范式拆：本文件只做分派与探测缓存，
//! 共享逻辑在 `common.rs`，macOS / Windows 各自实现同一组入口。

mod common;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
compile_error!("浏览器插件目前只实现 macOS 与 Windows");

pub use common::{ensure_latest, extension_status, managed_dir, uninstall, ExtensionStatus, EXT_ID};
pub use crate::software::InstalledApp as BrowserInfo;

use crate::software::InstalledApp;

use std::path::Path;
use std::sync::Mutex;

/// 登录时选择「系统默认浏览器」的伪 id
pub const DEFAULT_BROWSER_ID: &str = "default";

/// 浏览器探测要起 `sips` / PowerShell 取图标，结果进程内缓存。
static CACHE: Mutex<Option<Vec<InstalledApp>>> = Mutex::new(None);

/// 探测本机浏览器；`force=true` 忽略缓存（资源卡「重新检测」）。
pub fn detect_browsers(force: bool) -> Vec<BrowserInfo> {
    if !force {
        if let Ok(cache) = CACHE.lock() {
            if let Some(browsers) = cache.as_ref() {
                return browsers.clone();
            }
        }
    }
    let browsers = crate::software::browsers();
    if let Ok(mut cache) = CACHE.lock() {
        *cache = Some(browsers.clone());
    }
    browsers
}

/// 某个浏览器的扩展管理页地址（地址由平台文件给，360 安全浏览器是 `se://extensions/`）。
///
/// 资源卡的「安装到浏览器」弹窗要把地址显示出来，和 `open_extensions` 用同一份映射。
pub fn extension_url(browser_id: &str) -> &'static str {
    #[cfg(target_os = "macos")]
    {
        macos::extension_url(browser_id)
    }
    #[cfg(target_os = "windows")]
    {
        windows::extension_url(browser_id)
    }
}

/// 拉起某个浏览器的扩展管理页（地址由平台文件给，360 安全浏览器是 `se://extensions/`）。
///
/// Windows 不能直接把 `chrome://extensions` 交给浏览器进程：Chromium 会拦截命令行里的
/// 内部 URL，已开实例只打开一个新标签页。这里在 Windows 上聚焦浏览器后通过 UI Automation
/// 填地址栏（360 不暴露地址栏时退回键盘输入），见 `windows::open_extensions`。
pub fn open_extensions(browser_id: &str) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        open_url(browser_id, extension_url(browser_id))
    }
    #[cfg(target_os = "windows")]
    {
        let browsers = detect_browsers(false);
        let browser = browsers
            .iter()
            .find(|browser| browser.id == browser_id)
            .ok_or_else(|| format!("未检测到浏览器 {browser_id}"))?;
        windows::open_extensions(browser)
    }
}

/// 用指定浏览器打开一个 URL（OA 登录的 ticket 也走这里）。
pub fn open_url(browser_id: &str, url: &str) -> Result<(), String> {
    if browser_id == DEFAULT_BROWSER_ID {
        #[cfg(target_os = "macos")]
        {
            return macos::open_default(url);
        }
        #[cfg(target_os = "windows")]
        {
            return windows::open_default(url);
        }
    }
    let browsers = detect_browsers(false);
    let browser = browsers
        .iter()
        .find(|browser| browser.id == browser_id)
        .ok_or_else(|| format!("未检测到浏览器 {browser_id}"))?;
    #[cfg(target_os = "macos")]
    {
        macos::open_url(browser, url)
    }
    #[cfg(target_os = "windows")]
    {
        windows::open_url(browser, url)
    }
}

/// 该浏览器是否已经加载了托管目录里的扩展。
pub fn is_loaded(browser_id: &str, managed: &Path) -> bool {
    #[cfg(target_os = "macos")]
    {
        macos::is_loaded(browser_id, managed)
    }
    #[cfg(target_os = "windows")]
    {
        windows::is_loaded(browser_id, managed)
    }
}
