//! Windows：系统地址变更回调。
//!
//! 来源是 `NotifyUnicastIpAddressChange`——事件驱动，不轮询、不占线程。
//! 回调跑在系统线程上，只允许把代号 +1，不能做重活（判定在主循环里）。

use super::bump_generation;

pub(crate) fn spawn_signal() -> bool {
    use windows::Win32::Foundation::{ERROR_SUCCESS, HANDLE};
    use windows::Win32::NetworkManagement::IpHelper::{
        MIB_NOTIFICATION_TYPE, MIB_UNICASTIPADDRESS_ROW, MibInitialNotification,
        NotifyUnicastIpAddressChange,
    };
    use windows::Win32::Networking::WinSock::AF_UNSPEC;

    /// 注册时的第一次回调（`MibInitialNotification`）不是真变化，要跳过。
    unsafe extern "system" fn on_address_change(
        _context: *const core::ffi::c_void,
        _row: *const MIB_UNICASTIPADDRESS_ROW,
        kind: MIB_NOTIFICATION_TYPE,
    ) {
        if kind == MibInitialNotification {
            return;
        }
        bump_generation();
    }

    let mut handle = HANDLE::default();
    let status = unsafe {
        NotifyUnicastIpAddressChange(AF_UNSPEC, Some(on_address_change), None, false, &mut handle)
    };
    if status != ERROR_SUCCESS {
        eprintln!("[网络] 注册地址变更通知失败: {:?}", status);
        return false;
    }
    true
}
