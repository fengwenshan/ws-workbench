//! 「用其它应用打开目录」：菜单数据来自 [`crate::software::editors`]，
//! 这里只负责前端模型、缓存和按平台启动。
//!
//! 应用探测（`.app` / 注册表 / 常见目录 / `.cmd` 解析 / 图标）统一在 `software`，
//! 和浏览器列表共用同一套结果模型。

use std::sync::Mutex;

use serde::Serialize;
use tauri::AppHandle;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;

/// 打开方式菜单里的一项
#[derive(Debug, Clone, Serialize)]
pub struct OpenWithApp {
    /// 稳定标识，前端记住用户上次的选择
    pub id: String,
    /// 展示名（中文优先）
    pub name: String,
    /// `data:image/png;base64,...`；取不到图标时为 None
    pub icon: Option<String>,
    /// 平台默认应用（访达 / 资源管理器），菜单里标注「（默认）」
    pub is_default: bool,
}

/// 扫描结果缓存：图标提取要起 `sips`，没必要每次打开菜单都重算
static CACHE: Mutex<Option<Vec<OpenWithApp>>> = Mutex::new(None);

// ============================== 命令 ==============================

/// 列出本机可用的打开方式（首次调用会扫描并缓存）
///
/// 扫描要读注册表、还要起 PowerShell 批量取图标，冷启动几秒起步。这里必须走
/// `async` + `spawn_blocking`：同步命令在 Tauri 里跑在主线程上，会把首屏
/// （`app_ready`）一直堵在后面，表现就是启动时窗口不出来、鼠标一直转圈。
#[tauri::command]
pub async fn list_open_with_apps(app: AppHandle) -> Vec<OpenWithApp> {
    tauri::async_runtime::spawn_blocking(move || cached_scan(app))
        .await
        .unwrap_or_default()
}

/// 重新扫描（用户刚装完软件时用）
#[tauri::command]
pub async fn refresh_open_with_apps(app: AppHandle) -> Vec<OpenWithApp> {
    tauri::async_runtime::spawn_blocking(move || {
        let apps = scan(&app);
        if let Ok(mut cache) = CACHE.lock() {
            *cache = Some(apps.clone());
        }
        apps
    })
    .await
    .unwrap_or_default()
}

fn cached_scan(app: AppHandle) -> Vec<OpenWithApp> {
    if let Ok(cache) = CACHE.lock() {
        if let Some(apps) = cache.as_ref() {
            return apps.clone();
        }
    }
    let apps = scan(&app);
    if let Ok(mut cache) = CACHE.lock() {
        *cache = Some(apps.clone());
    }
    apps
}

/// 用指定应用打开目录。
///
/// 目录不存在时退到最近存在的上级目录，和原来的「打开」行为一致，
/// 返回不再需要实际打开的路径 —— 前端只看成功/失败。
#[tauri::command]
pub fn open_with(app: AppHandle, path: String, app_id: String) -> Result<(), String> {
    let target = crate::commands::nearest_existing_dir(&path);
    if !target.is_dir() {
        return Err(format!("路径不存在: {}", path));
    }
    let dir = target.to_string_lossy().to_string();
    platform_open(&app, &app_id, &dir)
}

// ============================== 扫描 ==============================

fn scan(app: &AppHandle) -> Vec<OpenWithApp> {
    let ctx = crate::commands::app_context(app);
    crate::software::editors(&ctx)
        .into_iter()
        .map(|app| OpenWithApp {
            id: app.id,
            name: app.name,
            icon: app.icon,
            is_default: app.is_default,
        })
        .collect()
}

fn platform_open(app: &AppHandle, app_id: &str, dir: &str) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        macos::open(app, app_id, dir)
    }
    #[cfg(target_os = "windows")]
    {
        windows::open(app, app_id, dir)
    }
}

