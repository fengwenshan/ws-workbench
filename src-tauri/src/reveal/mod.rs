//! 在系统文件管理器中定位并选中文件 / 目录。
//!
//! 打包产物定位、LANLink 文件卡的「打开文件夹」共用：macOS 在 Finder 里显示，
//! Windows 在资源管理器里显示。平台调用各自放在 `macos.rs` / `windows.rs`，
//! 这里只做选择与再导出；「路径不存在时退到上级目录」的兜底在
//! `commands::system::reveal_in_file_manager`，那是两个入口共用的门面。

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;

#[cfg(target_os = "macos")]
pub use macos::reveal_path;
#[cfg(target_os = "windows")]
pub use windows::reveal_path;

/// 其它平台（当前不发布）显式返回错误，避免调用方以为已经打开了。
#[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
pub fn reveal_path(_path: &str) -> Result<(), String> {
    Err("当前平台不支持在文件管理器中显示".to_string())
}
