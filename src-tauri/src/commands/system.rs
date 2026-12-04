//! 系统集成命令：打开目录/文件、目录校验、平台信息与外部应用定位。
//!
//! 「用哪个应用打开」在 [`crate::commands::openwith`] 里，这里只留通用的 shell 打开。

use std::path::{Path, PathBuf};

use tauri::{AppHandle, Manager};

use crate::apps::AppContext;
use crate::netinfo::NetworkInfo;
use crate::platform::PlatformInfo;

/// 查找最近的存在目录：若路径不存在，则逐级向上查找直至找到存在的父目录
pub(crate) fn nearest_existing_dir(path: &str) -> PathBuf {
    let mut cur = PathBuf::from(path);
    loop {
        if cur.exists() {
            return cur;
        }
        match cur.parent() {
            // 已到根目录仍不存在，返回原路径交由调用方报错
            Some(p) if p.as_os_str().is_empty() => return PathBuf::from(path),
            Some(p) => {
                let parent = p.to_path_buf();
                if parent == cur {
                    return PathBuf::from(path);
                }
                cur = parent;
            }
            None => return PathBuf::from(path),
        }
    }
}

pub(crate) fn open_path(path: &str) -> Result<(), String> {
    if !Path::new(path).exists() {
        return Err(format!("路径不存在: {}", path));
    }

    // Windows 交给 ShellExecute，和资源管理器里双击是同一条路；
    // 直接 CreateProcess 起 explorer.exe 在某些环境里不会真的弹出窗口
    #[cfg(target_os = "windows")]
    {
        return crate::process::shell_open(Path::new(path))
            .map_err(|e| format!("打开目录失败: {}", e));
    }

    #[cfg(target_os = "macos")]
    let cmd = "open";
    #[cfg(all(unix, not(target_os = "macos")))]
    let cmd = "xdg-open";

    #[cfg(not(target_os = "windows"))]
    {
        std::process::Command::new(cmd)
            .arg(path)
            .spawn()
            .map_err(|e| format!("打开失败: {}", e))?;
        Ok(())
    }
}

/// 决定这次该在文件管理器里定位谁。
///
/// 返回 `(目标路径, 是否定位文件 / 目录本身)`：
/// - 路径还在 → 定位它本身（选中）；
/// - 路径已经不在（接收方清理过下载目录、用户手动删了）→ 退到最近存在的上级目录，
///   第二个值为 `false`，调用方改为「打开该目录」，而不是在它的父目录里选中它。
fn reveal_target(path: &str) -> Result<(PathBuf, bool), String> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err("缺少文件路径".to_string());
    }

    let raw = Path::new(trimmed);
    if raw.exists() {
        return Ok((raw.to_path_buf(), true));
    }

    let dir = nearest_existing_dir(trimmed);
    if !dir.is_dir() {
        return Err(format!("路径不存在: {trimmed}"));
    }
    Ok((dir, false))
}

/// 在系统文件管理器中定位并选中路径（公共入口）。
///
/// 打包产物定位、LANLink 文件卡的「打开文件夹」共用这一份：
/// 目标存在时 macOS 是 Finder 的「在 Finder 中显示」（`open -R`）、
/// Windows 是资源管理器的选中效果（`explorer /select,`）；
/// 目标已被删除时退到最近存在的上级目录打开，至少让用户落在原来的位置。
pub(crate) fn reveal_in_file_manager(path: &str) -> Result<(), String> {
    let (target, select) = reveal_target(path)?;
    let target_str = target.to_string_lossy().to_string();
    if select {
        crate::reveal::reveal_path(&target_str)
    } else {
        open_path(&target_str)
    }
}

/// 当前是不是开发构建（`pnpm exec tauri dev` / debug 二进制）。
///
/// 前端据此显示 dev 标记；判断放 Rust 侧，和 `app_name`、单实例、窗口标题
/// 用的是同一套依据，不会出现「名字带 -dev 但没 dev 标记」这种错位。
#[tauri::command]
pub fn dev_build() -> bool {
    crate::is_dev_build()
}

/// 当前构建的应用显示名：开发版 `ws-workbench-dev`，发布版 `ws-workbench`。
///
/// 前端标题栏用它，保证和 macOS 菜单栏 / Dock、Windows 任务栏上的名字一致。
#[tauri::command]
pub fn app_name() -> String {
    crate::app_display_name()
}

/// 组装查找上下文：应用数据目录 / 资源目录 / 可执行文件目录。
///
/// 项目打包页、VPN 页共用这一份上下文，保证「用编辑器打开」与连接器探测看到同一批目录。
pub fn app_context(app: &AppHandle) -> AppContext {
    AppContext {
        data_dir: app.path().app_data_dir().ok(),
        resource_dir: app.path().resource_dir().ok(),
        exe_dir: std::env::current_exe()
            .ok()
            .and_then(|path| path.parent().map(|parent| parent.to_path_buf())),
    }
}

/// 打开目录；若目录不存在，自动降级打开最近存在的上级目录
/// 返回实际打开的路径，供前端提示
#[tauri::command]
pub fn open_dir(path: String) -> Result<String, String> {
    let target = nearest_existing_dir(&path);
    let target_str = target.to_string_lossy().to_string();
    // 若最终仍不存在，给出明确错误
    if !target.is_dir() {
        return Err(format!("路径不存在: {}", path));
    }
    open_path(&target_str)?;
    Ok(target_str)
}

/// 用系统默认程序打开文件（附件解密出来的临时文件等）。
///
/// 不走前端 plugin-shell 的 `open`：那条命令受 `shell:allow-open` 的 scope 正则限制，
/// 只放行 http(s)/mailto/tel，本地路径会被拒绝
/// （现场表现：点「打开」报「Scoped command argument at position 0 ... failed regex validation」）。
/// 这里复用 Rust 侧的 `open_path`，和 open_dir 一样不受前端 scope 约束。
#[tauri::command]
pub fn open_file(path: String) -> Result<(), String> {
    if !Path::new(&path).is_file() {
        return Err(format!("文件不存在: {}", path));
    }
    open_path(&path)
}

/// 在系统文件管理器中显示并选中路径（打包产物用）。
///
/// macOS 是 Finder 的「在 Finder 中显示」，Windows 是资源管理器的「显示更多选项」效果。
/// 具体实现见 [`reveal_in_file_manager`]，与 LANLink 的「打开文件夹」共用。
#[tauri::command]
pub fn reveal_path(path: String) -> Result<(), String> {
    reveal_in_file_manager(&path)
}

/// 本机是否还有这个文件。
///
/// 聊天的「重发」按它决定按钮显不显示：只记录过路径、文件已被删掉的消息不该给出
/// 一个点了必然失败的入口。只做一次 metadata 查询，不读内容。
#[tauri::command]
pub fn file_exists(path: String) -> bool {
    Path::new(&path).is_file()
}

// ============================== 平台与网络信息 ==============================

/// 平台信息：前端据此决定是否展示 Windows 专有的设置项
#[tauri::command]
pub fn get_platform_info() -> PlatformInfo {
    PlatformInfo::current()
}

/// 本机网络接口（MAC / IP）：设置页「运行环境」展示用
///
/// Windows 上要走一次 PowerShell（`Get-NetAdapter`），一两秒；同样不能同步跑在
/// 主线程上，否则打开设置页时整个窗口会卡住。
#[tauri::command]
pub async fn get_network_info() -> Result<NetworkInfo, String> {
    tauri::async_runtime::spawn_blocking(NetworkInfo::current)
        .await
        .map_err(|err| format!("读取网络信息失败: {err}"))?
}

/// Windows Terminal 的图标来源：包里真正的 `WindowsTerminal.exe`。
///
/// 菜单里的「终端」启动的是控制台程序，但图标要取 Windows Terminal 的：
/// `%LOCALAPPDATA%\Microsoft\WindowsApps\wt.exe` 是 0 字节的应用别名，
/// 从它身上只能抽到通用的「快捷方式」图标。
#[cfg(target_os = "windows")]
pub(crate) fn windows_terminal_icon() -> Option<PathBuf> {
    let dir = windows_terminal_package()?;
    let exe = dir.join("WindowsTerminal.exe");
    exe.is_file().then_some(exe)
}

/// `C:\Program Files\WindowsApps` 下版本最高的 Windows Terminal 包目录
#[cfg(target_os = "windows")]
fn windows_terminal_package() -> Option<PathBuf> {
    let apps = PathBuf::from(std::env::var_os("ProgramFiles")?).join("WindowsApps");
    let mut candidates: Vec<(Vec<u32>, PathBuf)> = std::fs::read_dir(&apps)
        .ok()?
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().to_string();
            let rest = name.strip_prefix("Microsoft.WindowsTerminal_")?;
            // 只要 x64 包，跳过 neutral 资源包
            if !name.contains("_x64__") {
                return None;
            }
            let version = rest
                .split('_')
                .next()?
                .split('.')
                .map(|part| part.parse::<u32>().unwrap_or(0))
                .collect();
            Some((version, entry.path()))
        })
        .collect();

    // 版本号逐段比较，避免字符串排序把 1.9 排到 1.24 后面
    candidates.sort_by(|a, b| a.0.cmp(&b.0));
    candidates.pop().map(|(_, path)| path)
}

/// PowerShell：装了 PowerShell 7 就用 pwsh，否则用系统自带的 Windows PowerShell
#[cfg(target_os = "windows")]
pub(crate) fn powershell_exe() -> Option<PathBuf> {
    if let Some(program_files) = std::env::var_os("ProgramFiles") {
        let pwsh = PathBuf::from(program_files).join(r"PowerShell\7\pwsh.exe");
        if pwsh.is_file() {
            return Some(pwsh);
        }
    }
    let root = std::env::var_os("SystemRoot").map(PathBuf::from)?;
    let legacy = root.join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    legacy.is_file().then_some(legacy)
}

/// 在终端里打开一个「已经确认存在」的目录。
///
/// 只有 `open_with` 的非 macOS 分支会用到：macOS 那边直接 `open -a Terminal.app`，
/// 走的是 `openwith` 里同一个启动函数，不需要这份平台分支。
#[cfg(target_os = "windows")]
pub(crate) fn open_terminal_dir(target_str: &str) -> Result<(), String> {
    // 走 shell 激活：工作目录交给 ShellExecuteW，控制台窗口由 shell 创建。
    // 用 CreateProcess + CREATE_NO_WINDOW 起 cmd 是拿不到窗口的。
    let shell = std::env::var_os("COMSPEC")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("cmd.exe"));
    crate::process::shell_launch(&shell, &["/K"], Some(Path::new(target_str)))
        .map_err(|e| format!("打开终端失败: {}", e))
}

#[cfg(all(unix, not(target_os = "macos")))]
pub(crate) fn open_terminal_dir(target_str: &str) -> Result<(), String> {
    let candidates = [
        "x-terminal-emulator",
        "gnome-terminal",
        "konsole",
        "xfce4-terminal",
        "xterm",
    ];
    let mut last_err = String::new();
    let mut opened = false;
    for cmd in candidates {
        match std::process::Command::new(cmd)
            .current_dir(target_str)
            .spawn()
        {
            Ok(_) => {
                opened = true;
                break;
            }
            Err(e) => last_err = e.to_string(),
        }
    }
    if !opened {
        return Err(format!("打开终端失败: {}", last_err));
    }

    Ok(())
}

/// 在 PowerShell 里打开目录：`-NoExit` 让窗口留着，工作目录交给 ShellExecuteW。
#[cfg(target_os = "windows")]
pub(crate) fn open_powershell_dir(target_str: &str) -> Result<(), String> {
    let shell = powershell_exe().ok_or_else(|| "没找到 PowerShell".to_string())?;
    crate::process::shell_launch(&shell, &["-NoExit"], Some(Path::new(target_str)))
        .map_err(|e| format!("打开 PowerShell 失败: {}", e))
}

/// 目录检测结果：判断记录里保存的目录是否还在
#[derive(serde::Serialize)]
pub struct DirCheck {
    pub exists: bool,
    pub is_dir: bool,
}

/// 只读检测路径状态，不创建、不修改任何东西。
///
/// 供前端在「分组上传目录 / 项目源目录」失效时给出提示；记录本身留在数据库里，
/// 用户重新选一个目录即可恢复（按实体 id 更新，不动笔记与附件元信息）。
#[tauri::command]
pub fn check_dir(path: String) -> DirCheck {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return DirCheck {
            exists: false,
            is_dir: false,
        };
    }
    let p = Path::new(trimmed);
    DirCheck {
        exists: p.exists(),
        is_dir: p.is_dir(),
    }
}

/// 前端首屏渲染完成：显示启动时隐藏的主窗口，并预热托盘 / 剪贴板面板。
///
/// 显示时机放在前端这里而不是 Rust 的 setup：Windows 冷启动 WebView2 慢，
/// 先显示还没画完的窗口会被系统标成「未响应」。
#[tauri::command]
pub fn app_ready(app: AppHandle) {
    crate::on_frontend_ready(&app);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reveal_target_rejects_empty_path() {
        assert!(reveal_target("").is_err());
        assert!(reveal_target("   ").is_err());
    }

    #[test]
    fn reveal_target_selects_existing_file() {
        let dir = std::env::temp_dir().join("ws-workbench-reveal-test");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.txt");
        std::fs::write(&file, b"x").unwrap();

        let (target, select) = reveal_target(&file.to_string_lossy()).unwrap();
        assert_eq!(target, file);
        assert!(select, "文件还在时要定位文件本身，不是在父目录里选中父目录");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reveal_target_falls_back_to_existing_ancestor() {
        // 文件已经不在：退到最近存在的上级目录，并且不要求「选中目录本身」
        let dir = std::env::temp_dir().join("ws-workbench-reveal-gone");
        std::fs::create_dir_all(&dir).unwrap();
        let gone = dir.join("deleted.zip");

        let (target, select) = reveal_target(&gone.to_string_lossy()).unwrap();
        assert_eq!(target, dir);
        assert!(!select);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn file_exists_only_accepts_regular_files() {
        let dir = std::env::temp_dir().join("ws-workbench-file-exists");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("kept.png");
        std::fs::write(&file, b"x").unwrap();

        assert!(file_exists(file.to_string_lossy().to_string()), "存在的文件应返回 true");
        // 目录 / 不存在的路径都不算「本地还有这个文件」
        assert!(!file_exists(dir.to_string_lossy().to_string()));
        assert!(!file_exists(dir.join("gone.png").to_string_lossy().to_string()));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
