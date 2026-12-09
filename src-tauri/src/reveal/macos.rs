//! macOS：`open -R` 即 Finder 的「在 Finder 中显示」，打开父目录并选中目标。

use std::path::Path;
use std::process::Command;

pub fn reveal_path(path: &str) -> Result<(), String> {
    let target = Path::new(path);
    if !target.exists() {
        return Err(format!("路径不存在: {}", path));
    }

    let output = Command::new("open")
        .arg("-R")
        .arg(target)
        .output()
        .map_err(|e| format!("在 Finder 中显示失败: {}", e))?;
    if output.status.success() {
        return Ok(());
    }

    let stderr = String::from_utf8_lossy(&output.stderr);
    Err(format!(
        "在 Finder 中显示失败（退出码 {:?}）：{}",
        output.status.code(),
        stderr.trim()
    ))
}
