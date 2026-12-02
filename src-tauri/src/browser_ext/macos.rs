//! macOS：浏览器探测、按浏览器打开地址、Chrome profile 位置与加载检测。

use std::path::{Path, PathBuf};
use std::process::Stdio;

use super::common::{profile_contains_path, BrowserInfo};

struct MacBrowser {
    id: &'static str,
    name: &'static str,
    bundles: &'static [&'static str],
    exe: &'static str,
    /// 只有 Chromium 系能「加载已解压的扩展程序」；Safari/Firefox 只用于登录打开
    supports_extensions: bool,
}

/// 只写常见安装拼写；装在别处或改名的包不参与探测。
const CATALOG: &[MacBrowser] = &[
    MacBrowser {
        id: "chrome",
        name: "Google Chrome",
        bundles: &["Google Chrome.app"],
        exe: "Google Chrome",
        supports_extensions: true,
    },
    MacBrowser {
        id: "edge",
        name: "Microsoft Edge",
        bundles: &["Microsoft Edge.app"],
        exe: "Microsoft Edge",
        supports_extensions: false,
    },
    MacBrowser {
        id: "safari",
        name: "Safari",
        bundles: &["Safari.app"],
        exe: "Safari",
        supports_extensions: false,
    },
    MacBrowser {
        id: "firefox",
        name: "Firefox",
        bundles: &["Firefox.app"],
        exe: "firefox",
        supports_extensions: false,
    },
    MacBrowser {
        id: "arc",
        name: "Arc",
        bundles: &["Arc.app"],
        exe: "Arc",
        supports_extensions: false,
    },
    MacBrowser {
        id: "brave",
        name: "Brave",
        bundles: &["Brave Browser.app"],
        exe: "Brave Browser",
        supports_extensions: false,
    },
];

fn bundle_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Some(home) = std::env::var_os("HOME") {
        roots.push(PathBuf::from(home).join("Applications"));
    }
    roots.push(PathBuf::from("/Applications"));
    roots.push(PathBuf::from("/System/Applications"));
    roots
}

fn find_bundle(spec: &MacBrowser) -> Option<PathBuf> {
    let roots = bundle_roots();
    for bundle in spec.bundles {
        for root in &roots {
            let path = root.join(bundle);
            if path.is_dir() {
                return Some(path);
            }
        }
    }
    None
}

pub fn detect() -> Vec<BrowserInfo> {
    CATALOG
        .iter()
        .filter_map(|spec| {
            let bundle = find_bundle(spec)?;
            let program = bundle.join("Contents/MacOS").join(spec.exe);
            if !program.is_file() {
                return None;
            }
            let icon = crate::commands::openwith::mac_icon(&bundle);
            Some(BrowserInfo::new(
                spec.id,
                spec.name,
                program,
                icon,
                spec.supports_extensions,
            ))
        })
        .collect()
}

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
