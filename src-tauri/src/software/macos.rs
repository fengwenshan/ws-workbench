//! macOS：`.app` 目录表探测 + 图标提取 + 浏览器目录。

use std::path::{Path, PathBuf};
use std::process::Command;

use base64::Engine as _;

use crate::apps::AppContext;

use super::InstalledApp;

struct MacApp {
    id: &'static str,
    name: &'static str,
    bundles: &'static [&'static str],
    fixed: Option<&'static str>,
}

/// 菜单顺序：文件管理器 → 编辑器 / IDE → 终端。
/// 只写常见的安装拼写；装在别处或改了名的包不参与探测。
const MAC_CATALOG: &[MacApp] = &[
    MacApp { id: "finder", name: "访达", bundles: &[], fixed: Some("/System/Library/CoreServices/Finder.app") },
    MacApp { id: "deepseek", name: "DeepSeek", bundles: &["DeepSeek Harness.app"], fixed: None },
    MacApp { id: "vscode", name: "VS Code", bundles: &["Visual Studio Code.app", "Visual Studio Code - Insiders.app"], fixed: None },
    MacApp { id: "trae", name: "Trae", bundles: &["Trae CN.app", "Trae.app", "TRAE SOLO CN.app"], fixed: None },
    MacApp { id: "cursor", name: "Cursor", bundles: &["Cursor.app"], fixed: None },
    MacApp { id: "xcode", name: "Xcode", bundles: &["Xcode.app"], fixed: None },
    MacApp { id: "intellij", name: "IntelliJ IDEA", bundles: &["IntelliJ IDEA.app", "IntelliJ IDEA Ultimate.app", "IntelliJ IDEA CE.app", "IntelliJ IDEA Community Edition.app"], fixed: None },
    MacApp { id: "pycharm", name: "PyCharm", bundles: &["PyCharm.app", "PyCharm Professional.app", "PyCharm CE.app", "PyCharm Community.app"], fixed: None },
    MacApp { id: "webstorm", name: "WebStorm", bundles: &["WebStorm.app"], fixed: None },
    MacApp { id: "goland", name: "GoLand", bundles: &["GoLand.app"], fixed: None },
    MacApp { id: "iterm", name: "iTerm", bundles: &["iTerm.app"], fixed: None },
    MacApp { id: "terminal", name: "终端", bundles: &["Terminal.app"], fixed: Some("/System/Applications/Utilities/Terminal.app") },
];

struct BrowserApp {
    id: &'static str,
    name: &'static str,
    bundles: &'static [&'static str],
    exe: &'static str,
    supports_extensions: bool,
}

const BROWSER_CATALOG: &[BrowserApp] = &[
    BrowserApp { id: "chrome", name: "Google Chrome", bundles: &["Google Chrome.app"], exe: "Google Chrome", supports_extensions: true },
    BrowserApp { id: "edge", name: "Microsoft Edge", bundles: &["Microsoft Edge.app"], exe: "Microsoft Edge", supports_extensions: true },
    BrowserApp { id: "safari", name: "Safari", bundles: &["Safari.app"], exe: "Safari", supports_extensions: false },
    BrowserApp { id: "firefox", name: "Firefox", bundles: &["Firefox.app"], exe: "firefox", supports_extensions: false },
    BrowserApp { id: "arc", name: "Arc", bundles: &["Arc.app"], exe: "Arc", supports_extensions: false },
    BrowserApp { id: "brave", name: "Brave", bundles: &["Brave Browser.app"], exe: "Brave Browser", supports_extensions: false },
];

fn app_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Some(home) = std::env::var_os("HOME") {
        roots.push(PathBuf::from(home).join("Applications"));
    }
    roots.push(PathBuf::from("/Applications"));
    roots.push(PathBuf::from("/System/Applications"));
    roots.push(PathBuf::from("/System/Applications/Utilities"));
    roots
}

/// 在 `/Applications`、`~/Applications`、系统目录里找 `spec` 对应的包
fn mac_bundle_path(spec: &MacApp) -> Option<PathBuf> {
    if let Some(fixed) = spec.fixed {
        let path = PathBuf::from(fixed);
        return path.exists().then_some(path);
    }
    let roots = app_roots();
    spec.bundles.iter().find_map(|name| {
        roots
            .iter()
            .map(|root| root.join(name))
            .find(|path| path.exists())
    })
}

fn browser_bundle(spec: &BrowserApp) -> Option<PathBuf> {
    let roots = app_roots();
    spec.bundles.iter().find_map(|name| {
        roots
            .iter()
            .map(|root| root.join(name))
            .find(|path| path.is_dir())
    })
}

pub fn editors(_ctx: &AppContext) -> Vec<InstalledApp> {
    MAC_CATALOG
        .iter()
        .filter_map(|spec| {
            let bundle = mac_bundle_path(spec)?;
            Some(InstalledApp::new(
                spec.id,
                spec.name,
                bundle.clone(),
                mac_icon(&bundle),
                spec.id == "finder",
                false,
            ))
        })
        .collect()
}

/// 按 id 重新找 `.app` 包；启动时用，保证菜单里看到的就是点下去启动的。
pub(crate) fn editor_bundle(id: &str) -> Option<PathBuf> {
    MAC_CATALOG
        .iter()
        .find(|spec| spec.id == id)
        .and_then(mac_bundle_path)
}

/// LaunchServices 里默认 http/https 处理器的 bundle id → 本应用的浏览器 id。
fn browser_id_for_bundle(bundle: &str) -> Option<&'static str> {
    match bundle {
        "com.google.chrome" => Some("chrome"),
        "com.microsoft.edgemac" => Some("edge"),
        "com.apple.safari" => Some("safari"),
        "org.mozilla.firefox" => Some("firefox"),
        "company.thebrowser.Browser" => Some("arc"),
        "com.brave.Browser" => Some("brave"),
        _ => None,
    }
}

/// 从 LaunchServices 的 secure plist 读默认浏览器；读不到就返回 None。
fn default_browser_id() -> Option<&'static str> {
    let home = std::env::var_os("HOME")?;
    let path = PathBuf::from(home)
        .join("Library/Preferences/com.apple.LaunchServices/com.apple.launchservices.secure.plist");
    let value = plist::Value::from_file(path).ok()?;
    let handlers = value.as_dictionary()?.get("LSHandlers")?.as_array()?;
    for scheme in ["https", "http"] {
        for handler in handlers {
            let Some(dict) = handler.as_dictionary() else {
                continue;
            };
            if dict.get("LSHandlerURLScheme").and_then(|v| v.as_string()) != Some(scheme) {
                continue;
            }
            let Some(bundle) = dict.get("LSHandlerRoleAll").and_then(|v| v.as_string()) else {
                continue;
            };
            if let Some(id) = browser_id_for_bundle(bundle) {
                return Some(id);
            }
        }
    }
    None
}

pub fn browsers() -> Vec<InstalledApp> {
    let default_id = default_browser_id();
    BROWSER_CATALOG
        .iter()
        .filter_map(|spec| {
            let bundle = browser_bundle(spec)?;
            let program = bundle.join("Contents/MacOS").join(spec.exe);
            if !program.is_file() {
                return None;
            }
            Some(InstalledApp::new(
                spec.id,
                spec.name,
                program,
                mac_icon(&bundle),
                default_id == Some(spec.id),
                spec.supports_extensions,
            ))
        })
        .collect()
}

/// 找出一个 `.app` 真正该用的图标文件。
///
/// 先读 `Info.plist` 的 `CFBundleIconFile`，再退化成和包同名的 `.icns`，
/// 最后才扫 `Resources` 里第一个 `.icns`。VS Code 的 Resources 里有 29 张
/// icns，直接扫会把语言文件图标当成应用图标。
fn mac_bundle_icon_path(bundle: &Path) -> Option<PathBuf> {
    let resources = bundle.join("Contents").join("Resources");
    let plist = bundle.join("Contents").join("Info.plist");

    if let Ok(output) = Command::new("/usr/bin/plutil")
        .args(["-convert", "json", "-o", "-"])
        .arg(&plist)
        .output()
    {
        if output.status.success() {
            if let Ok(meta) = serde_json::from_slice::<serde_json::Value>(&output.stdout) {
                if let Some(name) = meta.get("CFBundleIconFile").and_then(|value| value.as_str()) {
                    if !name.is_empty() {
                        let file = if name.to_ascii_lowercase().ends_with(".icns") {
                            name.to_string()
                        } else {
                            format!("{}.icns", name)
                        };
                        let candidate = resources.join(file);
                        if candidate.is_file() {
                            return Some(candidate);
                        }
                    }
                }
            }
        }
    }

    if let Some(stem) = bundle.file_stem().and_then(|stem| stem.to_str()) {
        let candidate = resources.join(format!("{}.icns", stem));
        if candidate.is_file() {
            return Some(candidate);
        }
    }

    std::fs::read_dir(&resources)
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .find(|path| {
            path.extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("icns"))
        })
}

/// 把一个 `.app` 的图标转成 64px PNG 的 data URL
pub(crate) fn mac_icon(bundle: &Path) -> Option<String> {
    let icns = mac_bundle_icon_path(bundle)?;

    let png = std::env::temp_dir().join(format!("ws-workbench-app-{}.png", uuid::Uuid::new_v4()));
    let converted = Command::new("/usr/bin/sips")
        .args(["-s", "format", "png", "-Z", "64"])
        .arg(&icns)
        .arg("--out")
        .arg(&png)
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false);
    let bytes = if converted {
        std::fs::read(&png).ok()
    } else {
        None
    };
    let _ = std::fs::remove_file(&png);
    let bytes = bytes?;
    Some(format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_launch_services_bundle_ids() {
        assert_eq!(browser_id_for_bundle("com.google.chrome"), Some("chrome"));
        assert_eq!(browser_id_for_bundle("com.apple.safari"), Some("safari"));
        assert_eq!(browser_id_for_bundle("org.mozilla.firefox"), Some("firefox"));
        assert_eq!(browser_id_for_bundle("unknown.browser"), None);
    }

    #[test]
    fn mac_scan_lists_installed_apps_with_valid_icons() {
        let apps = editors(&AppContext::default());
        assert!(!apps.is_empty(), "连访达都没探测到");
        assert_eq!(apps[0].id, "finder");
        assert!(apps[0].is_default, "访达要标成默认项");
        for app in &apps {
            if let Some(icon) = &app.icon {
                let encoded = icon
                    .strip_prefix("data:image/png;base64,")
                    .expect("图标必须是 data URL");
                let bytes = base64::engine::general_purpose::STANDARD
                    .decode(encoded)
                    .expect("图标 base64 解不开");
                assert_eq!(&bytes[..4], b"\x89PNG", "{} 的图标不是 PNG", app.name);
            }
        }
    }

    #[test]
    fn mac_catalog_puts_deepseek_after_finder() {
        let ids: Vec<&str> = MAC_CATALOG.iter().map(|spec| spec.id).collect();
        let finder = ids.iter().position(|id| *id == "finder").unwrap();
        let deepseek = ids.iter().position(|id| *id == "deepseek").unwrap();
        assert_eq!(deepseek, finder + 1);
        let spec = MAC_CATALOG.iter().find(|spec| spec.id == "deepseek").unwrap();
        assert_eq!(spec.name, "DeepSeek");
        assert_eq!(spec.bundles, &["DeepSeek Harness.app"]);
    }

    #[test]
    fn declared_bundle_icon_wins_over_directory_scan() {
        for spec in MAC_CATALOG {
            let Some(bundle) = mac_bundle_path(spec) else {
                continue;
            };
            let plist = bundle.join("Contents").join("Info.plist");
            let Ok(output) = Command::new("/usr/bin/plutil")
                .args(["-convert", "json", "-o", "-"])
                .arg(&plist)
                .output()
            else {
                continue;
            };
            if !output.status.success() {
                continue;
            }
            let Ok(meta) = serde_json::from_slice::<serde_json::Value>(&output.stdout) else {
                continue;
            };
            let Some(declared) = meta.get("CFBundleIconFile").and_then(|value| value.as_str()) else {
                continue;
            };
            if declared.is_empty() {
                continue;
            }
            let expected = if declared.to_ascii_lowercase().ends_with(".icns") {
                declared.to_string()
            } else {
                format!("{}.icns", declared)
            };
            let chosen = mac_bundle_icon_path(&bundle).expect("声明了图标却找不到文件");
            assert_eq!(
                chosen.file_name().and_then(|name| name.to_str()),
                Some(expected.as_str()),
                "{} 用了错误的 icns",
                spec.name
            );
        }
    }

    #[test]
    fn every_listed_app_resolves_to_a_bundle() {
        for app in editors(&AppContext::default()) {
            let spec = MAC_CATALOG
                .iter()
                .find(|spec| spec.id == app.id)
                .expect("菜单项必须来自目录表");
            assert!(mac_bundle_path(spec).is_some(), "{} 找不到包", app.name);
        }
    }

    #[test]
    fn browser_catalog_finds_chrome_when_installed() {
        let browsers = browsers();
        let Some(chrome) = browsers.iter().find(|app| app.id == "chrome") else {
            return;
        };
        assert!(chrome.program.is_file());
        assert!(chrome.supports_extensions);
        for app in &browsers {
            let expected = matches!(app.id.as_str(), "chrome" | "edge");
            assert_eq!(
                app.supports_extensions, expected,
                "{} 的 supports_extensions 不对",
                app.id
            );
        }
    }
}
