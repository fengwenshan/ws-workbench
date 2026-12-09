//! Windows：`explorer.exe /select,<path>` 打开父目录并选中目标。

use std::path::Path;
use std::process::{Command, Stdio};

// TODO(platform-verify:windows): 打包产物定位与 LANLink 文件卡的「打开文件夹」都能打开资源管理器并选中目标；验证步骤：在 Windows 上勾选「打包后在文件资源管理器中显示」后分别点「打包」和「打包 ZIP」（期望：打开 dist 所在目录并选中 dist 文件夹 / 选中同名 .zip 文件），再在局域网分享的聊天里点文件卡「打开文件夹」（期望：打开文件所在目录并选中该文件，而不是只打开目录）；期望：三处都落在正确的目录且目标处于选中态。
pub fn reveal_path(path: &str) -> Result<(), String> {
    let target = Path::new(path);
    if !target.exists() {
        return Err(format!("路径不存在: {}", path));
    }

    let explorer = std::env::var_os("SystemRoot")
        .map(|root| std::path::PathBuf::from(root).join("explorer.exe"))
        .filter(|exe| exe.is_file())
        .unwrap_or_else(|| std::path::PathBuf::from("explorer.exe"));

    // `/select,` 后面不能有空格；路径整体作为一个参数交给 Command 拼命令行。
    // explorer 成功时也可能返回非 0，所以只确认进程已经拉起，不等退出码。
    Command::new(explorer)
        .arg(format!("/select,{}", target.display()))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("在文件资源管理器中显示失败: {}", e))
}
