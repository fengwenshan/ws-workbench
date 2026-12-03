//! macOS：按浏览器打开地址、Chrome profile 位置与加载检测。
//! 浏览器探测在 `software`（`software::browsers()`），这里只做启动与扩展状态。

use std::path::{Path, PathBuf};
use std::process::Stdio;

use super::common::profile_contains_path;
use crate::software::InstalledApp;

/// 交给系统默认浏览器（LaunchServices）。
pub fn open_default(url: &str) -> Result<(), String> {
    std::process::Command::new("open")
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|err| format!("打开默认浏览器失败: {err}"))
}

/// 直接拉浏览器二进制打开地址；已开实例会把它转发成一个新标签页。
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

/// macOS 的 Chromium 浏览器各自有扩展页；Edge 用 `edge://extensions`。
pub fn extension_url(browser_id: &str) -> &'static str {
    match browser_id {
        "edge" => "edge://extensions",
        _ => "chrome://extensions",
    }
}

fn profile_roots(browser_id: &str) -> Vec<PathBuf> {
    let Some(home) = std::env::var_os("HOME") else {
        return Vec::new();
    };
    let relative = match browser_id {
        "chrome" => "Library/Application Support/Google/Chrome",
        "edge" => "Library/Application Support/Microsoft Edge",
        _ => return Vec::new(),
    };
    let root = PathBuf::from(home).join(relative);
    if root.is_dir() {
        vec![root]
    } else {
        Vec::new()
    }
}

pub fn is_loaded(browser_id: &str, managed: &Path) -> bool {
    if browser_id != "chrome" && browser_id != "edge" {
        return false;
    }
    profile_contains_path(&profile_roots(browser_id), managed, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extension_url_maps_chromium_browsers() {
        assert_eq!(extension_url("chrome"), "chrome://extensions");
        assert_eq!(extension_url("edge"), "edge://extensions");
    }

    #[test]
    #[ignore = "读本机 /Applications 并调用 sips，手动跑"]
    fn real_chrome_is_detected() {
        let browsers = crate::software::browsers();
        let chrome = browsers
            .iter()
            .find(|browser| browser.id == "chrome")
            .expect("本机应装 Google Chrome");
        assert!(chrome.program.is_file(), "Chrome 可执行文件不存在");
        assert!(!profile_roots("chrome").is_empty(), "Chrome profile 目录不存在");
    }
}
