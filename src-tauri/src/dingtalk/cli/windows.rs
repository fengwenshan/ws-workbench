//! Windows 上的 dws 定位与启动参数。
//!
//! 只认真正的 `.exe`：`Command::new` 不能直接执行 npm/pnpm 生成的 `.cmd` 包装脚本，
//! 而包管理器安装的包里本来就带 `vendor/dws.exe`。

use std::path::Path;
use std::path::PathBuf;
use std::process::Command;

pub fn tune(command: &mut Command) {
    use std::os::windows::process::CommandExt;
    // 打包通知是后台动作，不能弹出控制台黑框
    command.creation_flags(crate::process::CREATE_NO_WINDOW);
}

pub fn candidates() -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();

    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        // pnpm 全局（新版）：%LOCALAPPDATA%\pnpm\global\<n>\node_modules\.pnpm\...
        for version_dir in read_dirs(&PathBuf::from(&local).join("pnpm/global")) {
            let pnpm_dir = version_dir.join("node_modules/.pnpm");
            for package in read_dirs(&pnpm_dir) {
                let name = package
                    .file_name()
                    .map(|name| name.to_string_lossy().to_string())
                    .unwrap_or_default();
                if !name.starts_with("dingtalk-workspace-cli@") {
                    continue;
                }
                out.push(
                    package
                        .join("node_modules/dingtalk-workspace-cli/vendor/dws.exe"),
                );
            }
            out.push(
                version_dir.join("node_modules/dingtalk-workspace-cli/vendor/dws.exe"),
            );
        }
        // pnpm 旧布局 / 独立安装
        out.push(PathBuf::from(&local).join("pnpm/dws.exe"));
    }

    if let Some(profile) = std::env::var_os("USERPROFILE") {
        let profile = PathBuf::from(profile);
        out.push(profile.join(".local/bin/dws.exe"));
    }
    if let Some(appdata) = std::env::var_os("APPDATA") {
        out.push(
            PathBuf::from(appdata)
                .join("npm/node_modules/dingtalk-workspace-cli/vendor/dws.exe"),
        );
    }

    // PATH 上的 .exe 兜底
    for dir in std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()) {
        out.push(dir.join("dws.exe"));
    }
    out
}

fn read_dirs(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                out.push(path);
            }
        }
    }
    out
}
