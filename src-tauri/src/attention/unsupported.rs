//! macOS / 其他平台的空实现：任务栏红点只在 Windows 有。
//!
//! macOS 的「有未读」提示由 Dock 角标负责（lanshare 里的 `set_badge_count`），
//! 这里不再画第二处；提醒状态本身仍然生效，窗口回到前台后会通知前端切到
//! LANLink 页。

use tauri::AppHandle;

pub fn set_overlay(_app: &AppHandle, _on: bool) {}
