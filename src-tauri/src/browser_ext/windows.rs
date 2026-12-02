//! Windows：按浏览器打开地址、Chrome profile 位置与加载检测。
//! 浏览器探测在 `software`（`software::browsers()`），这里只做启动与扩展状态。

use std::path::{Path, PathBuf};
use std::process::Stdio;

use super::common::profile_contains_path;
use crate::software::InstalledApp;

// TODO(platform-verify:windows): Chrome 探测、扩展页与加载检测需在 Windows 实机验证；验证步骤：设置→资源点「安装」，确认 chrome://extensions 打开、加载解压目录后 2 秒内提示「已安装到 Google Chrome」；期望：扩展页打开、卡片状态变「已安装」。

/// 交给系统默认浏览器（ShellExecuteW）。
pub fn open_default(url: &str) -> Result<(), String> {
    crate::process::shell_open(Path::new(url))
}

pub fn open_url(browser: &InstalledApp, url: &str) -> Result<(), String> {
    std::process::Command::new(&browser.program)
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|err| format!("打开浏览器失败: {err}"))
}

fn chrome_profile_roots() -> Vec<PathBuf> {
    let Some(root) = std::env::var_os("LOCALAPPDATA") else {
        return Vec::new();
    };
    let root = PathBuf::from(root)
        .join("Google")
        .join("Chrome")
        .join("User Data");
    if root.is_dir() {
        vec![root]
    } else {
        Vec::new()
    }
}

pub fn is_loaded(browser_id: &str, managed: &Path) -> bool {
    if browser_id != "chrome" {
        return false;
    }
    profile_contains_path(&chrome_profile_roots(), managed, true)
}
