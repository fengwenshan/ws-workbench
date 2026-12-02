use tauri::AppHandle;

pub fn open(app: &AppHandle, app_id: &str, dir: &str) -> Result<(), String> {
    if app_id == "explorer" {
        return crate::commands::open_path(dir);
    }
    if app_id == "terminal" {
        return crate::commands::open_terminal_dir(dir);
    }
    if app_id == "powershell" {
        return crate::commands::open_powershell_dir(dir);
    }
    if app_id == "deepseek" {
        return crate::commands::deepseek::open_dir_workspace(app, dir);
    }
    let app_id = match app_id {
        "vscode" => crate::apps::AppId::Vscode,
        "idea" => crate::apps::AppId::Idea,
        "pycharm" => crate::apps::AppId::Pycharm,
        "webstorm" => crate::apps::AppId::Webstorm,
        "goland" => crate::apps::AppId::Goland,
        "rustrover" => crate::apps::AppId::Rustrover,
        "cursor" => crate::apps::AppId::Cursor,
        "trae" => crate::apps::AppId::Trae,
        other => return Err(format!("未知的打开方式: {}", other)),
    };
    let ctx = crate::commands::app_context(app);
    let location = crate::apps::locate(app_id, &ctx, "");
    if !location.available {
        return Err(format!("未找到 {}。{}", app_id.display_name(), location.note));
    }
    // 和菜单里的图标保持一致：启动器是 .cmd 时用背后的 exe
    let executable = crate::software::real_executable(std::path::Path::new(&location.path));
    crate::apps::finder::spawn_with_target(&executable, dir)
}
