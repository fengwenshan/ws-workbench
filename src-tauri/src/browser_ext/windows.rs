//! Windows：浏览器探测、按浏览器打开地址、Chrome profile 位置与加载检测。

use std::path::{Path, PathBuf};
use std::process::Stdio;

use super::common::{profile_contains_path, BrowserInfo};

// TODO(platform-verify:windows): Chrome 探测、扩展页与加载检测需在 Windows 实机验证；验证步骤：设置→资源点「安装」，确认 chrome://extensions 打开、加载解压目录后 2 秒内提示「已安装到 Google Chrome」；期望：扩展页打开、卡片状态变「已安装」。

pub fn detect() -> Vec<BrowserInfo> {
    let mut found: Vec<(&str, &str, PathBuf, bool)> = Vec::new();
    let program_roots = ["ProgramFiles", "ProgramFiles(x86)"].map(std::env::var_os);

    for key in ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"] {
        if let Some(root) = std::env::var_os(key) {
            let root = PathBuf::from(root);
            let chrome = root
                .join("Google")
                .join("Chrome")
                .join("Application")
                .join("chrome.exe");
            if chrome.is_file() {
                found.push(("chrome", "Google Chrome", chrome, true));
                break;
            }
        }
    }
    for root in &program_roots {
        if let Some(root) = root {
            let edge = PathBuf::from(root)
                .join("Microsoft")
                .join("Edge")
                .join("Application")
                .join("msedge.exe");
            if edge.is_file() {
                found.push(("edge", "Microsoft Edge", edge, false));
                break;
            }
        }
    }
    for root in &program_roots {
        if let Some(root) = root {
            let firefox = PathBuf::from(root)
                .join("Mozilla Firefox")
                .join("firefox.exe");
            if firefox.is_file() {
                found.push(("firefox", "Firefox", firefox, false));
                break;
            }
        }
    }

    let paths: Vec<&Path> = found.iter().map(|(_, _, path, _)| path.as_path()).collect();
    let icons = crate::commands::openwith::windows_icons(&paths);
    found
        .into_iter()
        .map(|(id, name, program, supports_extensions)| {
            let icon = icons.get(&program).cloned();
            BrowserInfo::new(id, name, program, icon, supports_extensions)
        })
        .collect()
}

/// 交给系统默认浏览器（ShellExecuteW）。
pub fn open_default(url: &str) -> Result<(), String> {
    crate::process::shell_open(Path::new(url))
}

pub fn open_url(browser: &BrowserInfo, url: &str) -> Result<(), String> {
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
    // Windows 路径大小写不敏感
    profile_contains_path(&chrome_profile_roots(), managed, true)
}
