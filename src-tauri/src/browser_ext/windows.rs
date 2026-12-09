//! Windows：按浏览器打开地址、Chromium profile 位置与加载检测。
//! 浏览器探测在 `software`（`software::browsers()`），这里只做启动与扩展状态。

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use base64::{engine::general_purpose::STANDARD as B64, Engine as _};

use super::common::profile_contains_path;
use crate::software::InstalledApp;

// TODO(platform-verify:windows): 正常完整性的应用里点「设置→资源→浏览器插件→安装到浏览器→打开扩展页」后，Chrome/Edge/360 应停在各自扩展管理页且没有失败提示；本机开发版跑在低完整性沙箱，UIPI 会拦输入，只完成了 PowerShell 5.1 直连脚本验证。验证步骤：在普通终端执行 scripts\dev-restart.ps1 后逐个点击；期望：扩展页打开、状态更新。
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

/// 打开扩展管理页。
///
/// Chromium 会拦截外部命令行里的 `chrome://` / `edge://` / `se://`：浏览器已开时
/// `chrome.exe chrome://extensions` 只会得到一个「新标签页」。所以这里先聚焦浏览器，
/// 再用 UI Automation 把地址写进 omnibox（Chrome / Edge 的 `OmniboxViewViews`）。
/// 360 的窗口不暴露 UIA 编辑框，退回键盘 `Ctrl+L` + 剪贴板粘贴（绕过中文输入法）+ Enter。
///
/// 脚本里只出现 ASCII；路径、进程名、URL 以 base64 传入，避免中文路径和引号问题。
/// 复杂脚本必须走 `-EncodedCommand`，否则 PowerShell 的 `-Command` 会吞掉 here-string 的引号。
pub fn open_extensions(browser: &InstalledApp) -> Result<(), String> {
    let script = extension_script(browser)?;

    crate::winps::run_encoded_with_timeout_ms(&script, Duration::from_secs(20))
        .map(|_| ())
        .map_err(|err| {
            format!(
                "打开扩展页失败，请手动在浏览器地址栏输入 {url}（{err}）",
                url = extension_url(&browser.id)
            )
        })
}

fn extension_script(browser: &InstalledApp) -> Result<String, String> {
    let process = browser
        .program
        .file_stem()
        .and_then(|stem| stem.to_str())
        .filter(|stem| !stem.is_empty())
        .ok_or_else(|| "无法识别浏览器进程名".to_string())?;
    let url = extension_url(&browser.id);
    let program = B64.encode(browser.program.to_string_lossy().as_bytes());
    Ok(OPEN_EXTENSIONS_SCRIPT
        .replace("__PROGRAM_B64__", &program)
        .replace("__PROCESS_B64__", &B64.encode(process.as_bytes()))
        .replace("__URL_B64__", &B64.encode(url.as_bytes())))
}

const OPEN_EXTENSIONS_SCRIPT: &str = r##"
$program = [Text.Encoding]::UTF8.GetString([Convert]::FromBase64String('__PROGRAM_B64__'))
$processName = [Text.Encoding]::UTF8.GetString([Convert]::FromBase64String('__PROCESS_B64__'))
$url = [Text.Encoding]::UTF8.GetString([Convert]::FromBase64String('__URL_B64__'))

$p = Get-Process -Name $processName -ErrorAction SilentlyContinue |
    Where-Object { $_.MainWindowHandle -ne 0 } |
    Select-Object -First 1
if (-not $p) {
    Start-Process -FilePath $program | Out-Null
    $deadline = (Get-Date).AddSeconds(10)
    do {
        Start-Sleep -Milliseconds 300
        $p = Get-Process -Name $processName -ErrorAction SilentlyContinue |
            Where-Object { $_.MainWindowHandle -ne 0 } |
            Select-Object -First 1
    } while (-not $p -and (Get-Date) -lt $deadline)
}
if (-not $p) { throw 'browser window not found' }

Add-Type @"
using System;
using System.Runtime.InteropServices;
public static class WsBrowserFocus {
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr hWnd, int nCmdShow);
    [DllImport("user32.dll")] public static extern bool BringWindowToTop(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool AttachThreadInput(uint idAttach, uint idAttachTo, bool fAttach);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint pid);
    [DllImport("kernel32.dll")] public static extern uint GetCurrentThreadId();
    [DllImport("user32.dll")] public static extern void keybd_event(byte bVk, byte bScan, uint dwFlags, UIntPtr dwExtraInfo);
}
"@

[void][WsBrowserFocus]::ShowWindow($p.MainWindowHandle, 9)
[void][WsBrowserFocus]::BringWindowToTop($p.MainWindowHandle)
# Tap Alt to release the Windows foreground lock before SetForegroundWindow.
[WsBrowserFocus]::keybd_event(0x12, 0, 0, [UIntPtr]::Zero)
Start-Sleep -Milliseconds 80
[WsBrowserFocus]::keybd_event(0x12, 0, 2, [UIntPtr]::Zero)
Start-Sleep -Milliseconds 80
$foreground = [WsBrowserFocus]::GetForegroundWindow()
[uint32]$foregroundPid = 0
$foregroundThread = [WsBrowserFocus]::GetWindowThreadProcessId($foreground, [ref]$foregroundPid)
$currentThread = [WsBrowserFocus]::GetCurrentThreadId()
if ($foregroundThread -ne 0 -and $foregroundThread -ne $currentThread) {
    [void][WsBrowserFocus]::AttachThreadInput($currentThread, $foregroundThread, $true)
    [void][WsBrowserFocus]::SetForegroundWindow($p.MainWindowHandle)
    [void][WsBrowserFocus]::AttachThreadInput($currentThread, $foregroundThread, $false)
} else {
    [void][WsBrowserFocus]::SetForegroundWindow($p.MainWindowHandle)
}
Start-Sleep -Milliseconds 400

$foreground = [WsBrowserFocus]::GetForegroundWindow()
[uint32]$foregroundPid = 0
[void][WsBrowserFocus]::GetWindowThreadProcessId($foreground, [ref]$foregroundPid)
if ($foregroundPid -ne $p.Id) {
    $shell = New-Object -ComObject WScript.Shell
    [void]$shell.AppActivate($p.Id)
    Start-Sleep -Milliseconds 400
    $foreground = [WsBrowserFocus]::GetForegroundWindow()
    [void][WsBrowserFocus]::GetWindowThreadProcessId($foreground, [ref]$foregroundPid)
}
if ($foregroundPid -ne $p.Id) { throw 'browser window did not come to foreground' }

$sent = $false
if ($processName -notlike '*360*') {
    try {
        Add-Type -AssemblyName UIAutomationClient
        Add-Type -AssemblyName UIAutomationTypes
        $root = [System.Windows.Automation.AutomationElement]::FromHandle($p.MainWindowHandle)
        $condition = New-Object System.Windows.Automation.PropertyCondition -ArgumentList ([System.Windows.Automation.AutomationElement]::ControlTypeProperty), ([System.Windows.Automation.ControlType]::Edit)
        $edits = $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $condition)
        $bar = $null
        for ($i = 0; $i -lt $edits.Count; $i++) {
            $candidate = $edits.Item($i)
            if ($candidate.Current.IsOffscreen) { continue }
            $candidateId = $candidate.Current.AutomationId
            $candidateClass = $candidate.Current.ClassName
            if ($candidateClass -eq 'OmniboxViewViews' -or
                $candidateId -eq 'view_1017' -or
                ($candidateId -eq 'input' -and $candidateClass -eq 'truncate')) {
                $bar = $candidate
                break
            }
        }
        if ($bar) {
            $bar.SetFocus()
            $pattern = $bar.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
            $pattern.SetValue($url)
            Start-Sleep -Milliseconds 250
            $shell = New-Object -ComObject WScript.Shell
            $shell.SendKeys('{ENTER}')
            $sent = $true
        }
    } catch {
    }
}

if (-not $sent) {
    $shell = New-Object -ComObject WScript.Shell
    $shell.SendKeys('^l')
    Start-Sleep -Milliseconds 250
    # 360's address bar follows the active IME, so typing turns se:// into Chinese
    # punctuation. Paste through the clipboard to bypass the IME.
    $oldClipboard = $null
    $restoreClipboard = $false
    try {
        $oldClipboard = Get-Clipboard -Raw -ErrorAction Stop
        $restoreClipboard = $true
    } catch {
    }
    Set-Clipboard -Value $url
    $shell.SendKeys('^v')
    Start-Sleep -Milliseconds 250
    $shell.SendKeys('{ENTER}')
    Start-Sleep -Milliseconds 200
    if ($restoreClipboard) {
        try { Set-Clipboard -Value $oldClipboard } catch { }
    }
}

Write-Output 'ok'
"##;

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

    #[test]
    fn extension_script_embeds_all_values() {
        let browser = InstalledApp::new(
            "chrome",
            "Google Chrome",
            PathBuf::from(r"C:\Program Files\Google\Chrome\Application\chrome.exe"),
            None,
            false,
            true,
        );
        let script = extension_script(&browser).unwrap();
        assert!(!script.contains("__PROGRAM_B64__"));
        assert!(!script.contains("__PROCESS_B64__"));
        assert!(!script.contains("__URL_B64__"));
        assert!(!script.contains("chrome://extensions"));
        assert!(script.is_ascii());
    }
}
