//! 本机软件探测：打开方式（编辑器 / 终端）与浏览器共用路径、图标和结果模型。
//!
//! 这里只负责「装了什么、在哪、图标是什么」；怎么启动由 `openwith` / `browser_ext`
//! 各自负责，避免把「探测」和「启动」混在一起。

use std::path::PathBuf;

use serde::Serialize;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
compile_error!("本机软件探测只实现 macOS 与 Windows");

/// 探测到的一个应用。
#[derive(Debug, Clone, Serialize)]
pub struct InstalledApp {
    pub id: String,
    pub name: String,
    /// `data:image/png;base64,...`
    pub icon: Option<String>,
    /// 启动对象：macOS 是 `.app` 包，Windows 是 exe / 图标来源；不发给前端
    #[serde(skip)]
    pub program: PathBuf,
    /// 打开方式里的默认项（访达 / 资源管理器）
    pub is_default: bool,
    /// 能否加载 Chrome 扩展（目前只有 Chrome；Safari / Firefox 只用于登录打开）
    pub supports_extensions: bool,
}

impl InstalledApp {
    pub fn new(
        id: &str,
        name: &str,
        program: PathBuf,
        icon: Option<String>,
        is_default: bool,
        supports_extensions: bool,
    ) -> Self {
        Self {
            id: id.to_string(),
            name: name.to_string(),
            icon,
            program,
            is_default,
            supports_extensions,
        }
    }
}

/// 「打开方式」里的应用：文件管理器 → 编辑器 / IDE → 终端。
pub fn editors(ctx: &crate::apps::AppContext) -> Vec<InstalledApp> {
    #[cfg(target_os = "macos")]
    {
        macos::editors(ctx)
    }
    #[cfg(target_os = "windows")]
    {
        windows::editors(ctx)
    }
}

/// 登录 / 扩展安装用的浏览器列表。
pub fn browsers() -> Vec<InstalledApp> {
    #[cfg(target_os = "macos")]
    {
        macos::browsers()
    }
    #[cfg(target_os = "windows")]
    {
        windows::browsers()
    }
}

#[cfg(target_os = "macos")]
pub(crate) use macos::editor_bundle;
#[cfg(target_os = "macos")]
pub(crate) use macos::mac_icon;
#[cfg(target_os = "windows")]
pub(crate) use windows::{real_executable, windows_app_meta, windows_icons};
