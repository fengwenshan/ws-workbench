//! macOS：Google Chrome 探测、扩展页拉起、Chrome profile 位置与加载检测。

use std::path::{Path, PathBuf};
use std::process::Stdio;

use super::common::{profile_contains_path, BrowserInfo};

/// 找 `/Applications` 与 `~/Applications` 里的 Chrome；没装就不进列表。
pub fn detect() -> Vec<BrowserInfo> {
    let Some(bundle) = chrome_bundle() else {
        return Vec::new();
    };
    let program = bundle.join("Contents/MacOS/Google Chrome");
    if !program.is_file() {
        return Vec::new();
    }
    let icon = crate::commands::openwith::mac_icon(&bundle);
    vec![BrowserInfo::new(
        "chrome",
        "Google Chrome",
        program,
        icon,
    )]
}

fn chrome_bundle() -> Option<PathBuf> {
    let mut roots = Vec::new();
    if let Some(home) = std::env::var_os("HOME") {
        roots.push(PathBuf::from(home).join("Applications"));
    }
    roots.push(PathBuf::from("/Applications"));
    roots
        .iter()
        .map(|root| root.join("Google Chrome.app"))
        .find(|path| path.is_dir())
}

/// 直接拉 Chrome 二进制并带上扩展页地址；已开实例会把它转发成一个新标签页。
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
    let Some(home) = std::env::var_os("HOME") else {
        return Vec::new();
    };
    let root = PathBuf::from(home).join("Library/Application Support/Google/Chrome");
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
    profile_contains_path(&chrome_profile_roots(), managed, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "读本机 /Applications 并调用 sips，手动跑"]
    fn real_chrome_is_detected() {
        let browsers = detect();
        let chrome = browsers
            .iter()
            .find(|browser| browser.id == "chrome")
            .expect("本机应装 Google Chrome");
        assert!(chrome.program.is_file(), "Chrome 可执行文件不存在");
        assert!(!chrome_profile_roots().is_empty(), "Chrome profile 目录不存在");
    }
}
