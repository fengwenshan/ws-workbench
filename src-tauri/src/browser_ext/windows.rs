//! Windows：按浏览器打开地址、Chromium profile 位置与加载检测。
//! 浏览器探测在 `software`（`software::browsers()`），这里只做启动与扩展状态。

use std::path::{Path, PathBuf};
use std::process::Stdio;

use super::common::profile_contains_path;
use crate::software::InstalledApp;

// TODO(platform-verify:windows): 360 安全浏览器的 `se://extensions/` 与 profile 加载检测、Edge 的
// `edge://extensions/` 与加载检测需在实机再确认一次；验证步骤：设置→资源→浏览器插件卡片分别选
// 「360安全浏览器」「Microsoft Edge」点「安装」，确认打开的是各自的扩展管理页，加载托管目录后 2 秒内
// 卡片变「已安装」；期望：扩展页打开、状态更新。
// 本机已核对：360se.exe 在 C:\app\360\360se6\Application，profile 在安装目录下的 User Data。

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

/// 各浏览器的扩展管理页地址：Chromium 各有各的 scheme，不能统一写 `chrome://extensions`。
pub fn extension_url(browser_id: &str) -> &'static str {
    match browser_id {
        "360se" => "se://extensions/",
        "edge" => "edge://extensions/",
        _ => "chrome://extensions",
    }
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

fn edge_profile_roots() -> Vec<PathBuf> {
    let Some(root) = std::env::var_os("LOCALAPPDATA") else {
        return Vec::new();
    };
    let root = PathBuf::from(root)
        .join("Microsoft")
        .join("Edge")
        .join("User Data");
    if root.is_dir() {
        vec![root]
    } else {
        Vec::new()
    }
}

/// 360 安全浏览器的 profile 目录。
///
/// 它跟着安装目录走（本机 `C:\app\360\360se6\User Data`），也兼容按用户安装时的
/// `%APPDATA%\360se6\User Data`；两个都存在就都查。
fn se360_profile_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Some(program) = crate::software::locate_360se() {
        if let Some(install_root) = program.parent().and_then(Path::parent) {
            let data = install_root.join("User Data");
            if data.is_dir() {
                roots.push(data);
            }
        }
    }
    if let Some(appdata) = std::env::var_os("APPDATA") {
        let data = PathBuf::from(appdata).join("360se6").join("User Data");
        if data.is_dir() {
            roots.push(data);
        }
    }
    roots
}

pub fn is_loaded(browser_id: &str, managed: &Path) -> bool {
    match browser_id {
        "chrome" => profile_contains_path(&chrome_profile_roots(), managed, true),
        "edge" => profile_contains_path(&edge_profile_roots(), managed, true),
        "360se" => profile_contains_path(&se360_profile_roots(), managed, true),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extension_page_follows_the_browser() {
        assert_eq!(extension_url("360se"), "se://extensions/");
        assert_eq!(extension_url("edge"), "edge://extensions/");
        assert_eq!(extension_url("chrome"), "chrome://extensions");
        assert_eq!(extension_url("firefox"), "chrome://extensions");
    }
}
