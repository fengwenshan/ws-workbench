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

/// 用 AppleScript 在已运行的浏览器里新开扩展页标签。
///
/// 直接把 `chrome://extensions` 交给浏览器命令行时，已开的 Chromium 只当普通参数，
/// 经常只激活窗口、不导航；所以 macOS 和 Windows 一样，要主动把扩展页放进标签。
fn extension_tab_script(browser_id: &str) -> Option<(&'static str, String)> {
    let (app, url) = match browser_id {
        "chrome" => ("Google Chrome", "chrome://extensions"),
        "edge" => ("Microsoft Edge", "edge://extensions"),
        _ => return None,
    };
    let script = format!(
        r#"tell application "{app}"
  activate
  if (count of windows) = 0 then
    make new window
  end if
  make new tab at end of tabs of window 1 with properties {{URL:"{url}"}}
  set active tab index of window 1 to (count of tabs of window 1)
end tell"#
    );
    Some((app, script))
}

pub fn open_extensions(browser_id: &str) -> Result<(), String> {
    let Some((app, script)) = extension_tab_script(browser_id) else {
        return Err(format!("macOS 暂不支持打开 {browser_id} 的扩展页"));
    };
    let output = crate::process::hidden("/usr/bin/osascript")
        .args(["-e", &script])
        .output()
        .map_err(|err| format!("运行 AppleScript 失败: {err}"))?;
    if !output.status.success() {
        let detail = String::from_utf8_lossy(&output.stderr);
        let detail = detail.trim();
        let hint = if detail.contains("-1743") || detail.to_lowercase().contains("not authorized") {
            "；请在系统设置 → 隐私与安全性 → 自动化中允许 ws-workbench 控制浏览器"
        } else {
            ""
        };
        return Err(format!("打开 {app} 扩展页失败: {detail}{hint}"));
    }
    Ok(())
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
    fn extension_tab_script_targets_running_browser() {
        let (app, script) = extension_tab_script("chrome").unwrap();
        assert_eq!(app, "Google Chrome");
        assert!(script.contains("chrome://extensions"));
        assert!(script.contains("make new tab"));
        let (app, script) = extension_tab_script("edge").unwrap();
        assert_eq!(app, "Microsoft Edge");
        assert!(script.contains("edge://extensions"));
        assert!(extension_tab_script("safari").is_none());
    }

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
