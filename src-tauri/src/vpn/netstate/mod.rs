//! 网络状态诊断快照（平台分派）
//!
//! 只用于排障：把「网卡 / 地址 / 路由 / DNS / NRPT / Dnscache」拍一张快照写进
//! worker.log。代价是起一次 PowerShell（几百毫秒到几秒），所以**不能放在连接的
//! 关键路径上**：成功路径一律用异步版本（`worker::Worker::dump_network_state_async`），
//! 只有失败路径才同步拍。
//!
//! 平台差异只在本目录分派：`windows.rs` 用结构化查询拼一段文本；其它平台没有
//! 等价的一次性快照，返回 `None`，调用方跳过并当作正常情况。

#[cfg(target_os = "windows")]
mod windows;

/// 采集诊断文本：`if_index` 为 0 时拍全局网络状态。
///
/// - `None`：这个平台没有实现（不是错误，跳过即可）；
/// - `Some(Ok(text))`：快照正文；
/// - `Some(Err(e))`：采集失败的原因（同样要写进日志，否则现场无从判断）。
pub fn collect(if_index: u32) -> Option<Result<String, String>> {
    #[cfg(target_os = "windows")]
    {
        return Some(windows::collect(if_index));
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = if_index;
        None
    }
}
