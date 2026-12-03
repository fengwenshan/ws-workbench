//! macOS 上的 dws 定位与环境补齐。
//!
//! 优先用 pnpm / npm 全局安装里的 **Go 二进制**（`vendor/dws`）：
//! 包管理器装出来的 `dws` 是个 `#!/usr/bin/env node` 包装脚本，而从 Finder 启动的
//! 应用 PATH 里通常没有 node，直接跑会报 `env: node: No such file`。
//! 找不到 vendor 二进制时才退回 PATH 上的包装脚本，并把常见 node 目录补进 PATH。

use std::path::Path;
use std::path::PathBuf;
use std::process::Command;

/// GUI 进程的 PATH 往往只有 `/usr/bin:/bin:/usr/sbin:/sbin`，补齐常见安装位置，
/// 让包装脚本里的 `env node` 能解析到 node。
const EXTRA_DIRS: &[&str] = &[
    "/opt/homebrew/bin",
    "/usr/local/bin",
    "/usr/bin",
    "/bin",
    "/usr/sbin",
    "/sbin",
];

pub fn tune(command: &mut Command) {
    let mut path = std::env::var_os("PATH").unwrap_or_default();
    for dir in EXTRA_DIRS {
        path.push(":");
        path.push(dir);
    }
    if let Some(home) = std::env::var_os("HOME") {
        let home = PathBuf::from(home);
        for dir in [
            home.join(".local/bin"),
            home.join("Library/pnpm"),
            home.join(".nvm/versions/node"),
        ] {
            path.push(":");
            path.push(dir.to_string_lossy().as_ref());
        }
        // nvm 的 node 在版本子目录里：~/.nvm/versions/node/<ver>/bin
        if let Ok(entries) = std::fs::read_dir(home.join(".nvm/versions/node")) {
            for entry in entries.flatten() {
                let bin = entry.path().join("bin");
                if bin.is_dir() {
                    path.push(":");
                    path.push(bin.to_string_lossy().as_ref());
                }
            }
        }
    }
    command.env("PATH", path);
}

pub fn candidates() -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    let home = std::env::var_os("HOME").map(PathBuf::from);

    if let Some(home) = home {
        // pnpm 全局：<global>/<n>/node_modules/.pnpm/dingtalk-workspace-cli@<ver>/node_modules/.../vendor/dws
        for version_dir in read_dirs(&home.join("Library/pnpm/global")) {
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
                        .join("node_modules/dingtalk-workspace-cli/vendor/dws"),
                );
            }
            out.push(version_dir.join("node_modules/dingtalk-workspace-cli/vendor/dws"));
        }
        // npm 全局与常见的用户级安装
        out.push(
            home.join(".npm-global/lib/node_modules/dingtalk-workspace-cli/vendor/dws"),
        );
        out.push(home.join(".local/bin/dws"));
        out.push(home.join("Library/pnpm/dws"));
    }

    // PATH 上的包装脚本最后兜底
    for dir in std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()) {
        out.push(dir.join("dws"));
    }
    out.push(PathBuf::from("/opt/homebrew/bin/dws"));
    out.push(PathBuf::from("/usr/local/bin/dws"));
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
