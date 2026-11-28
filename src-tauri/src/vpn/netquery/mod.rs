//! 一次取回「网卡 / 默认路由 / 接口跃点数」三张表（平台分派）。
//!
//! 这三张表只用来算「本地出口 + 直连网段」，没有任何一步需要单独的结果。分开取在
//! Windows 上要起三次 `powershell.exe`，实机合计 4.6 秒，全压在「点连接到能用」的
//! 路上；Windows 侧因此改成一个脚本一次取回（见 `windows.rs`）。
//!
//! macOS 的 `netstat` / `ifconfig` 是毫秒级，没有合并的必要，直接用 `route` 里的
//! 三个入口，行为和以前完全一样。

#[cfg(target_os = "windows")]
mod windows;

use super::route::{DefaultRoute, InterfaceInfo, InterfaceMetric};

/// 采集三张表；任何一张取不到就按空表处理（调用方本来也是 `unwrap_or_default`）。
pub fn capture() -> (Vec<InterfaceInfo>, Vec<DefaultRoute>, Vec<InterfaceMetric>) {
    #[cfg(target_os = "windows")]
    {
        return windows::capture();
    }
    #[cfg(not(target_os = "windows"))]
    {
        (
            super::route::list_interfaces().unwrap_or_default(),
            super::route::list_default_routes().unwrap_or_default(),
            super::route::list_interface_metrics().unwrap_or_default(),
        )
    }
}
