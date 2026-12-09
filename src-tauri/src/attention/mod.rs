//! 「有消息没看」的任务栏提醒状态。
//!
//! 触发条件：LANLink 收到对方发来的消息，而主窗口当前不在前台（最小化、
//! 被别的窗口挡住、或者关闭后隐藏到托盘）。
//!
//! - Windows：任务栏按钮右下角盖一个红点（`ITaskbarList3::SetOverlayIcon`），
//!   这是系统认可的未读标记，不换应用图标、不影响托盘图标；
//! - macOS / 其他：不重复画（Dock 角标由 lanshare 的 `set_badge_count` 负责）。
//!
//! 主窗口回到前台（点任务栏按钮、Alt+Tab、托盘左键打开主界面等）就清掉红点；
//! 调用方拿到 `true` 后发 `lan-share://attention`，前端只切到 LANLink 页，
//! 不定位到某条消息——用户要的是「进去看」，不是「跳到那条」。

use std::sync::atomic::{AtomicBool, Ordering};

use tauri::{AppHandle, Manager};

#[cfg(target_os = "windows")]
#[path = "windows.rs"]
mod platform;

#[cfg(not(target_os = "windows"))]
#[path = "unsupported.rs"]
mod platform;

/// 主窗口回到前台后发给前端的提醒事件：只要切到 LANLink 页。
pub const EVENT_ATTENTION: &str = "lan-share://attention";

/// 是否处于「有消息没看」的提醒状态（红点亮着）。
static ACTIVE: AtomicBool = AtomicBool::new(false);

/// 收到对方发来的消息时调用：主窗口不在前台才点亮任务栏红点。
///
/// 已经在提醒状态时直接返回，避免每条消息都去碰一次 COM / 任务栏。
pub fn notify_message(app: &AppHandle) {
    if window_focused(app) {
        // 用户正看着应用（无论在哪个页），不打断也不留红点
        return;
    }
    if ACTIVE.swap(true, Ordering::Relaxed) {
        return;
    }
    platform::set_overlay(app, true);
}

/// 主窗口回到前台：清掉红点，返回此前是否处于提醒状态。
pub fn clear_on_foreground(app: &AppHandle) -> bool {
    if !ACTIVE.swap(false, Ordering::Relaxed) {
        return false;
    }
    platform::set_overlay(app, false);
    true
}

fn window_focused(app: &AppHandle) -> bool {
    app.get_webview_window("main")
        .and_then(|window| window.is_focused().ok())
        .unwrap_or(false)
}
