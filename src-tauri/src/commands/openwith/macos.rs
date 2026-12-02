use std::process::Command;

use tauri::AppHandle;

pub fn open(app: &AppHandle, app_id: &str, dir: &str) -> Result<(), String> {
    let bundle = crate::software::editor_bundle(app_id)
        .ok_or_else(|| format!("未知的打开方式或应用没有安装: {app_id}"))?;

    // 访达就用 shell open，等价于双击目录
    if app_id == "finder" {
        return crate::commands::open_path(dir);
    }

    // DeepSeek 不能把目录当参数传：写请求文件后唤起，工作区由 DSH 插件打开
    if app_id == "deepseek" {
        return crate::commands::deepseek::open_dir_workspace(app, dir);
    }

    let output = Command::new("/usr/bin/open")
        .arg("-a")
        .arg(&bundle)
        .arg(dir)
        .output()
        .map_err(|err| format!("打开失败: {}", err))?;
    if output.status.success() {
        Ok(())
    } else {
        let reason = String::from_utf8_lossy(&output.stderr).trim().to_string();
        Err(format!(
            "用 {} 打开失败{}",
            app_id,
            if reason.is_empty() {
                String::new()
            } else {
                format!(": {}", reason)
            }
        ))
    }
}

