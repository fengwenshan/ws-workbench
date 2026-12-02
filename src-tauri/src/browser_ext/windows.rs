//! Windows：Google Chrome 探测、扩展页拉起、Chrome profile 位置与加载检测。

use std::path::{Path, PathBuf};
use std::process::Stdio;

use super::common::{profile_contains_path, BrowserInfo};

// TODO(platform-verify:windows): Chrome 探测、扩展页与加载检测需在 Windows 实机验证；验证步骤：设置→资源点「安装」，确认 chrome://extensions 打开、加载解压目录后 2 秒内提示「已安装到 Google Chrome」；期望：扩展页打开、卡片状态变「已安装」。

pub fn detect() -> Vec<BrowserInfo> {
    let Some(program) = chrome_program() else {
        return Vec::new();
    };
    let icon = crate::commands::openwith::windows_icons(&[program.as_path()])
        .get(&program)
        .cloned();
    vec![BrowserInfo::new(
        "chrome",
        "Google Chrome",
        program,
        icon,
    )]
}

fn chrome_program() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    for key in ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"] {
        if let Some(root) = std::env::var_os(key) {
            candidates.push(
                PathBuf::from(root)
                    .join("Google")
                    .join("Chrome")
                    .join("Application")
                    .join("chrome.exe"),
            );
        }
    }
    candidates.into_iter().find(|path| path.is_file())
}

pub fn open_extensions(browser: &BrowserInfo) -> Result<(), String> {
    std::process::Command::new(&browser.program)
        .arg("chrome://extensions")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|err| format!("打开 Chrome 扩展页失败: {err}"))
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
