//! Windows：打开方式应用探测（注册表 / 常见目录 / `.cmd` 解析）+ 浏览器目录 + 图标提取。

use std::path::{Path, PathBuf};

use crate::apps::AppContext;

use super::InstalledApp;

/// 菜单顺序：编辑器 / IDE；文件管理器、终端、PowerShell 在 `desktop_entries` 里补。
/// 顺序和 DeepSeek Harness 的 open-in-app 一致，装了哪个才出现哪个。
const DESKTOP_EDITORS: &[(&str, &str, crate::apps::AppId)] = &[
    ("vscode", "VS Code", crate::apps::AppId::Vscode),
    ("idea", "IntelliJ IDEA", crate::apps::AppId::Idea),
    ("pycharm", "PyCharm", crate::apps::AppId::Pycharm),
    ("webstorm", "WebStorm", crate::apps::AppId::Webstorm),
    ("goland", "GoLand", crate::apps::AppId::Goland),
    ("rustrover", "RustRover", crate::apps::AppId::Rustrover),
    ("cursor", "Cursor", crate::apps::AppId::Cursor),
    ("trae", "Trae", crate::apps::AppId::Trae),
    ("deepseek", "DeepSeek", crate::apps::AppId::DeepSeek),
];

struct Entry {
    id: &'static str,
    name: &'static str,
    icon_from: Option<PathBuf>,
}

impl Entry {
    fn simple(id: &'static str, name: &'static str, executable: Option<PathBuf>) -> Self {
        Self {
            id,
            name,
            icon_from: executable,
        }
    }
}

pub fn editors(ctx: &AppContext) -> Vec<InstalledApp> {
    collect(desktop_entries(ctx))
}

/// 菜单条目：文件管理器 → 本机装了的外部编辑器 → 终端 / PowerShell。
fn desktop_entries(ctx: &AppContext) -> Vec<Entry> {
    let mut entries: Vec<Entry> = vec![Entry::simple(
        "explorer",
        "资源管理器",
        system_exe("explorer.exe"),
    )];

    for &(id, name, app_id) in DESKTOP_EDITORS {
        let location = crate::apps::locate(app_id, ctx, "");
        if location.available {
            // 找到的是 `.cmd` 启动器时换成它背后的 exe，图标才对
            let exec = real_executable(Path::new(&location.path));
            entries.push(Entry::simple(id, name, Some(exec)));
        }
    }

    // 终端：启动走 cmd（Windows 11 下控制台默认由 Windows Terminal 承载），
    // 图标从 WindowsTerminal.exe 取
    let icon_from = crate::commands::windows_terminal_icon().or_else(|| system_exe("cmd.exe"));
    entries.push(Entry {
        id: "terminal",
        name: "终端",
        icon_from,
    });

    let powershell = crate::commands::powershell_exe();
    entries.push(Entry::simple("powershell", "PowerShell", powershell));
    entries
}

fn collect(mut entries: Vec<Entry>) -> Vec<InstalledApp> {
    let mut icons = {
        let paths = entries
            .iter()
            .filter_map(|entry| entry.icon_from.as_deref())
            .collect::<Vec<_>>();
        windows_icons(&paths)
    };

    // 受限环境里 PowerShell 可能读不了 WindowsApps 目录，这时终端图标
    // 退回 cmd.exe 的，别让菜单里空一格
    let terminal_icon_missing = entries
        .iter()
        .find(|entry| entry.id == "terminal")
        .and_then(|entry| entry.icon_from.as_deref())
        .is_some_and(|path| !icons.contains_key(path));
    if terminal_icon_missing {
        if let Some(cmd) = system_exe("cmd.exe") {
            if let Some(entry) = entries.iter_mut().find(|entry| entry.id == "terminal") {
                entry.icon_from = Some(cmd.clone());
            }
            icons.extend(windows_icons(&[cmd.as_path()]));
        }
    }

    entries
        .into_iter()
        .map(|entry| {
            let icon = entry
                .icon_from
                .as_deref()
                .and_then(|path| icons.get(path).cloned());
            InstalledApp::new(
                entry.id,
                entry.name,
                entry.icon_from.unwrap_or_default(),
                icon,
                entry.id == "explorer",
                false,
            )
        })
        .collect()
}

/// 系统目录里的可执行文件。
///
/// explorer.exe 在 `%SystemRoot%` 下，cmd.exe 在 `%SystemRoot%\System32`，
/// 两个位置都找一遍。
fn system_exe(name: &str) -> Option<PathBuf> {
    let root = std::env::var_os("SystemRoot").map(PathBuf::from)?;
    for candidate in [root.join(name), root.join("System32").join(name)] {
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// 从 `.cmd` / `.bat` 启动器里找出它真正启动的 exe。
pub(crate) fn real_executable(path: &Path) -> PathBuf {
    let is_shim = path
        .extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| ext.eq_ignore_ascii_case("cmd") || ext.eq_ignore_ascii_case("bat"))
        .unwrap_or(false);
    if !is_shim {
        return path.to_path_buf();
    }
    shim_target(path).unwrap_or_else(|| path.to_path_buf())
}

fn shim_target(shim: &Path) -> Option<PathBuf> {
    let text = std::fs::read_to_string(shim).ok()?;
    let dir = shim.parent()?;
    for raw in text.split(['"', '\r', '\n']) {
        let token = raw.trim();
        if !token.to_ascii_lowercase().ends_with(".exe") {
            continue;
        }
        let candidate = if let Some(rest) = token.strip_prefix("%~dp0") {
            dir.join(rest.trim_start_matches(['\\', '/']))
        } else if Path::new(token).is_absolute() {
            PathBuf::from(token)
        } else {
            continue;
        };
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// 360 安全浏览器的可执行文件名。
const SE360_EXE: &str = "360se.exe";

/// 卸载表里的 DisplayName 是否指向 360 安全浏览器。
///
/// 不能只匹配「360」：同一厂商还注册了安全卫士、极速浏览器、驱动等条目。
fn is_360se_name(display_name: &str) -> bool {
    let name = display_name.trim();
    name.contains("360安全浏览器") || name.to_ascii_lowercase().contains("360se")
}

fn is_360se_exe(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .map(|name| name.eq_ignore_ascii_case(SE360_EXE))
        .unwrap_or(false)
}

/// 定位 360 安全浏览器。
///
/// 它允许装到用户自选目录（本机是 `C:\app\360\360se6`），写死默认路径会漏，
/// 所以先查卸载表（`DisplayIcon` / `InstallLocation`），再退回常见默认目录。
pub(crate) fn locate_360se() -> Option<PathBuf> {
    use crate::apps::registry::{index, parse_display_icon};

    for entry in &index().uninstall {
        if !is_360se_name(&entry.display_name) {
            continue;
        }
        if let Some(icon) = parse_display_icon(&entry.display_icon) {
            if icon.is_file() && is_360se_exe(&icon) {
                return Some(icon);
            }
        }
        let location = entry.install_location.trim();
        if location.is_empty() {
            continue;
        }
        let root = Path::new(location);
        for candidate in [root.join(SE360_EXE), root.join("Application").join(SE360_EXE)] {
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    for key in ["ProgramFiles(x86)", "ProgramFiles", "LOCALAPPDATA"] {
        let Some(base) = std::env::var_os(key) else {
            continue;
        };
        let candidate = PathBuf::from(base)
            .join("360")
            .join("360se6")
            .join("Application")
            .join(SE360_EXE);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

pub fn browsers() -> Vec<InstalledApp> {
    let mut found: Vec<(&str, &str, PathBuf, bool)> = Vec::new();
    let program_roots = ["ProgramFiles", "ProgramFiles(x86)"].map(std::env::var_os);

    for key in ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"] {
        if let Some(root) = std::env::var_os(key) {
            let chrome = PathBuf::from(root)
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
    if let Some(se360) = locate_360se() {
        found.push(("360se", "360安全浏览器", se360, true));
    }
    for root in &program_roots {
        if let Some(root) = root {
            let edge = PathBuf::from(root)
                .join("Microsoft")
                .join("Edge")
                .join("Application")
                .join("msedge.exe");
            if edge.is_file() {
                // Edge 也是 Chromium，支持「加载已解压的扩展程序」，扩展页是 edge://extensions/
                found.push(("edge", "Microsoft Edge", edge, true));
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
    let icons = windows_icons(&paths);
    found
        .into_iter()
        .map(|(id, name, program, supports_extensions)| {
            let icon = icons.get(&program).cloned();
            // TODO(platform-verify:windows): 默认浏览器 https UserChoice 尚未映射到 is_default，default 登录会回退 ticket；验证步骤：Windows 设 Chrome 为默认后点登录，期望走 cookies 桥；期望：/rsprj/web/ 不跳登录页。
            InstalledApp::new(id, name, program, icon, false, supports_extensions)
        })
        .collect()
}

/// 从可执行文件里顺带读到的展示信息：文件描述 + 图标。
#[derive(Debug, Clone)]
pub(crate) struct WindowsAppMeta {
    pub name: String,
    pub icon: Option<String>,
}

/// 批量取「可执行文件路径 → 展示名 + 64px 图标」，弹窗拦截的规则/记录列表用。
pub(crate) fn windows_app_meta(
    paths: &[&Path],
) -> std::collections::HashMap<PathBuf, WindowsAppMeta> {
    use std::collections::HashMap;

    let mut metas: HashMap<PathBuf, WindowsAppMeta> = HashMap::new();
    if paths.is_empty() {
        return metas;
    }
    let list = paths
        .iter()
        .map(|path| format!("'{}'", path.to_string_lossy().replace('\'', "''")))
        .collect::<Vec<_>>()
        .join(",");
    let script = WINDOWS_ICON_SCRIPT.replace("{LIST}", &list);

    #[derive(serde::Deserialize)]
    struct MetaEntry {
        path: String,
        #[serde(default)]
        png: String,
        #[serde(default)]
        desc: String,
    }

    let Ok(value) = crate::winps::run_json(&script) else {
        return metas;
    };
    for entry in crate::winps::parse_list::<MetaEntry>(value) {
        let path = PathBuf::from(&entry.path);
        let fallback = path
            .file_stem()
            .map(|stem| stem.to_string_lossy().to_string())
            .unwrap_or_else(|| entry.path.clone());
        let name = entry.desc.trim().to_string();
        metas.insert(
            path,
            WindowsAppMeta {
                name: if name.is_empty() { fallback } else { name },
                icon: if entry.png.is_empty() {
                    None
                } else {
                    Some(format!("data:image/png;base64,{}", entry.png))
                },
            },
        );
    }
    metas
}

/// 从一组可执行文件里批量取 64px 图标，返回「可执行文件路径 → data URL」。
pub(crate) fn windows_icons(paths: &[&Path]) -> std::collections::HashMap<PathBuf, String> {
    use std::collections::HashMap;

    let mut icons: HashMap<PathBuf, String> = HashMap::new();
    if paths.is_empty() {
        return icons;
    }

    let list = paths
        .iter()
        .map(|path| format!("'{}'", path.to_string_lossy().replace('\'', "''")))
        .collect::<Vec<_>>()
        .join(",");

    let script = WINDOWS_ICON_SCRIPT.replace("{LIST}", &list);

    #[derive(serde::Deserialize)]
    struct IconEntry {
        path: String,
        png: String,
    }

    let Ok(value) = crate::winps::run_json(&script) else {
        return icons;
    };
    for entry in crate::winps::parse_list::<IconEntry>(value) {
        if entry.png.is_empty() {
            continue;
        }
        icons.insert(
            PathBuf::from(&entry.path),
            format!("data:image/png;base64,{}", entry.png),
        );
    }
    icons
}

/// 批量提取图标的 PowerShell 脚本，`{LIST}` 会被替换成 `@('C:\a.exe','C:\b.exe')`
const WINDOWS_ICON_SCRIPT: &str = r#"Add-Type -AssemblyName System.Drawing
$shellReady = $false
try {
  Add-Type -TypeDefinition 'using System;using System.Runtime.InteropServices;public static class WsIconShell{[DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern uint PrivateExtractIcons(string file,int index,int cx,int cy,IntPtr[] icons,uint[] ids,uint count,uint flags);[DllImport("user32.dll")] public static extern bool DestroyIcon(IntPtr icon);}'
  $shellReady = $true
} catch { }
$paths = @({LIST})
$out = @()
foreach ($path in $paths) {
  if (-not (Test-Path -LiteralPath $path)) { continue }
  $desc = ''
  try { $desc = ([System.Diagnostics.FileVersionInfo]::GetVersionInfo($path)).FileDescription } catch { }
  $icon = $null
  $handle = [IntPtr]::Zero
  if ($shellReady) {
    try {
      $handles = New-Object IntPtr[] 1
      $ids = New-Object uint32[] 1
      $count = [WsIconShell]::PrivateExtractIcons($path, 0, 64, 64, $handles, $ids, 1, 0)
      if ($count -gt 0 -and $handles[0] -ne [IntPtr]::Zero) {
        $handle = $handles[0]
        $icon = [System.Drawing.Icon]::FromHandle($handle)
      }
    } catch { }
  }
  if ($null -eq $icon) {
    try { $icon = [System.Drawing.Icon]::ExtractAssociatedIcon($path) } catch { }
  }
  if ($null -eq $icon) { continue }
  try {
    $bitmap = $icon.ToBitmap()
    $stream = New-Object System.IO.MemoryStream
    $bitmap.Save($stream, [System.Drawing.Imaging.ImageFormat]::Png)
    $out += [pscustomobject]@{ path = $path; png = [Convert]::ToBase64String($stream.ToArray()); desc = [string]$desc }
    $stream.Dispose()
    $bitmap.Dispose()
  } catch { }
  finally {
    if ($handle -ne [IntPtr]::Zero) { [void][WsIconShell]::DestroyIcon($handle) }
    $icon.Dispose()
  }
}
ConvertTo-Json -InputObject @($out) -Compress"#;

#[cfg(test)]
mod tests {
    use super::*;

    /// 真机验证：Windows 上能从可执行文件里取到 PNG 图标
    #[test]
    fn icons_are_extracted_from_executables() {
        let exe = system_exe("explorer.exe").expect("系统里应该有 explorer.exe");
        let icons = windows_icons(&[exe.as_path()]);
        let icon = icons
            .get(exe.as_path())
            .expect("explorer.exe 应该能取到图标");
        assert!(icon.starts_with("data:image/png;base64,"), "实际: {}", icon);
        assert!(icon.len() > 200, "图标数据太短: {}", icon.len());
    }

    /// 弹窗拦截用同一段脚本多取一个 `FileDescription` 当作应用展示名
    #[test]
    fn app_meta_reads_display_name_and_icon() {
        let exe = system_exe("explorer.exe").expect("系统里应该有 explorer.exe");
        let metas = windows_app_meta(&[exe.as_path()]);
        let meta = metas
            .get(exe.as_path())
            .expect("explorer.exe 应该能取到展示信息");
        assert!(!meta.name.trim().is_empty(), "展示名不能为空");
        let icon = meta.icon.as_deref().expect("explorer.exe 应该有图标");
        assert!(icon.starts_with("data:image/png;base64,"), "实际: {icon}");
    }

    /// 取不到图标时安静返回空表，不影响菜单
    #[test]
    fn missing_executable_has_no_icon() {
        let icons = windows_icons(&[Path::new(r"C:\definitely\not\here.exe")]);
        assert!(icons.is_empty());
    }

    /// 测试目录：放 `target/test-tmp` 下，避免受限环境里 %TEMP% 不可写
    fn test_dir(name: &str) -> PathBuf {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target/test-tmp")
            .join(name);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// `.cmd` 启动器要换成它背后真正的 exe，否则图标是脚本的通用图标
    #[test]
    fn cmd_shim_resolves_to_the_real_executable() {
        let dir = test_dir("trae-shim");
        let bin = dir.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let exe = dir.join("Trae CN.exe");
        std::fs::write(&exe, b"stub").unwrap();
        let shim = bin.join("trae.cmd");
        std::fs::write(
            &shim,
            "@echo off\r\n\"%~dp0..\\Trae CN.exe\" \"%~dp0..\\resources\\app\\out\\cli.js\" %*\r\n",
        )
        .unwrap();

        let resolved = real_executable(&shim);
        assert_eq!(
            resolved.canonicalize().unwrap(),
            exe.canonicalize().unwrap(),
            "实际解析到: {}",
            resolved.display()
        );
        assert_eq!(real_executable(&exe), exe);
    }

    /// 真机自检：菜单里每一项都该有图标（除了确实没有图标的项）
    #[test]
    fn desktop_menu_has_icons_for_every_entry() {
        let apps = editors(&AppContext::default());
        let mut missing = Vec::new();
        for app in &apps {
            match &app.icon {
                Some(icon) => assert!(
                    icon.starts_with("data:image/png;base64,"),
                    "{} 的图标不是 data URL",
                    app.id
                ),
                None => missing.push(app.id.clone()),
            }
        }
        for required in ["terminal", "powershell", "vscode"] {
            assert!(
                apps.iter()
                    .any(|app| app.id == required && app.icon.is_some()),
                "{} 没有图标，缺失项: {:?}",
                required,
                missing
            );
        }
    }

    /// 真机：终端图标来自 WindowsTerminal.exe（不是 0 字节的 wt.exe 别名），
    /// PowerShell 也有图标
    #[test]
    fn terminal_and_powershell_icons_are_extracted() {
        if let Some(icon_path) = crate::commands::windows_terminal_icon() {
            let icons = windows_icons(&[icon_path.as_path()]);
            let icon = icons
                .get(&icon_path)
                .expect("WindowsTerminal.exe 应该能取到图标");
            assert!(icon.starts_with("data:image/png;base64,"));
            assert!(icon.len() > 500, "图标数据太短: {}", icon.len());
        }

        let powershell = crate::commands::powershell_exe().expect("系统里应该有 PowerShell");
        let icons = windows_icons(&[powershell.as_path()]);
        assert!(
            icons.contains_key(&powershell),
            "PowerShell 没取到图标: {}",
            powershell.display()
        );
    }

    /// Chromium 内核的三个浏览器（Chrome / 360 安全浏览器 / Edge）都支持「加载已解压插件」，
    /// Firefox 不参与资源卡。
    #[test]
    fn browser_catalog_marks_only_chromium_browsers_as_extension_capable() {
        for app in browsers() {
            let expected = matches!(app.id.as_str(), "chrome" | "360se" | "edge");
            assert_eq!(
                app.supports_extensions, expected,
                "{} 的 supports_extensions 不对",
                app.id
            );
        }
    }

    /// 卸载表里的 DisplayName 判定：只认 360 安全浏览器，别把卫士 / 极速误算进来
    #[test]
    fn se360_name_matching_is_narrow() {
        assert!(is_360se_name("360安全浏览器"));
        assert!(is_360se_name("360安全浏览器 16.1"));
        assert!(is_360se_name("360SE6"));
        assert!(!is_360se_name("360安全卫士"));
        assert!(!is_360se_name("360极速浏览器"));
        assert!(!is_360se_name("Google Chrome"));
    }

    /// exe 判定按文件名比较，大小写不敏感
    #[test]
    fn se360_exe_matching_ignores_case() {
        assert!(is_360se_exe(Path::new(r"C:\app\360\360se6\Application\360se.exe")));
        assert!(is_360se_exe(Path::new(r"C:\app\360\360se6\Application\360SE.EXE")));
        assert!(!is_360se_exe(Path::new(r"C:\app\360\360se6\Application\360se6.exe")));
    }

    /// 实机自检：读本机注册表 / 默认目录，确认 360 安全浏览器能被列进浏览器目录
    #[test]
    #[ignore = "读本机注册表，手动跑"]
    fn real_360se_is_detected() {
        let program = locate_360se().expect("本机应装 360 安全浏览器");
        assert!(program.is_file(), "定位到的不存在: {}", program.display());
        let catalog = browsers();
        let se360 = catalog
            .iter()
            .find(|app| app.id == "360se")
            .expect("浏览器目录里应有 360se");
        assert!(se360.supports_extensions);
        assert_eq!(se360.name, "360安全浏览器");
        assert_eq!(
            se360.program.canonicalize().unwrap(),
            program.canonicalize().unwrap()
        );
    }
}
