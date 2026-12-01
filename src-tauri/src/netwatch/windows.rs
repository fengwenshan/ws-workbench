//! Windows：系统地址 / 路由变更回调。
//!
//! 来源是 `NotifyUnicastIpAddressChange` 与 `NotifyRouteChange2`——都是事件驱动，
//! 不轮询、不占线程。回调跑在系统线程上，只允许把代号 +1，不能做重活（判定在
//! 主循环里做）。
//!
//! 为什么两份都要挂：
//!
//! - **地址变更**覆盖换 Wi-Fi、拔网线、DHCP 续租；
//! - **路由变更**覆盖「地址没变、默认网关变了」——换路由器、另一台 VPN 客户端
//!   抢走默认路由都属于这种。只挂地址变更时它检测不到，隧道会一直以为自己是通的。
//!
//! 我们自己也改路由（注入 / 回收隧道网段），同样会触发路由回调。主循环收到后
//! 会重新采一次物理出口再比对，物理出口没变就不通知订阅方，代价只是后台多一次
//! 采集（Windows 上一次合并查询约 2 秒），不影响连接本身。

use std::sync::atomic::{AtomicIsize, Ordering};

use windows::Win32::Foundation::{ERROR_SUCCESS, HANDLE};
use windows::Win32::NetworkManagement::IpHelper::{
    CancelMibChangeNotify2, MIB_IPFORWARD_ROW2, MIB_NOTIFICATION_TYPE, MIB_UNICASTIPADDRESS_ROW,
    MibInitialNotification, NotifyRouteChange2, NotifyUnicastIpAddressChange,
};
use windows::Win32::Networking::WinSock::AF_UNSPEC;

use super::bump_generation;

/// 两个注册句柄。
///
/// 留着是为了退出时 `CancelMibChangeNotify2`，避免回调在进程收尾阶段还进来；
/// 也避免「注册完就把句柄丢掉、看不出是有意还是忘了」这种写法。
static ADDRESS_HANDLE: AtomicIsize = AtomicIsize::new(0);
static ROUTE_HANDLE: AtomicIsize = AtomicIsize::new(0);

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

unsafe extern "system" fn on_route_change(
    _context: *const core::ffi::c_void,
    _row: *const MIB_IPFORWARD_ROW2,
    kind: MIB_NOTIFICATION_TYPE,
) {
    if kind == MibInitialNotification {
        return;
    }
    bump_generation();
}

/// 注册两份变更通知。任意一份成功就算可用：另一份失败只降级，不影响主流程。
pub(crate) fn spawn_signal() -> bool {
    let address = register_address_change();
    let route = register_route_change();
    if !address && !route {
        eprintln!("[网络] 地址变更与路由变更通知都没注册成功，换网后不会自动重拨");
    } else if !route {
        eprintln!("[网络] 路由变更通知注册失败：地址没变、只换网关时检测不到");
    }
    address || route
}

fn register_address_change() -> bool {
    let mut handle = HANDLE::default();
    let status = unsafe {
        NotifyUnicastIpAddressChange(AF_UNSPEC, Some(on_address_change), None, false, &mut handle)
    };
    if status != ERROR_SUCCESS {
        eprintln!("[网络] 注册地址变更通知失败: {:?}", status);
        return false;
    }
    ADDRESS_HANDLE.store(handle.0 as isize, Ordering::Relaxed);
    true
}

fn register_route_change() -> bool {
    let mut handle = HANDLE::default();
    let status = unsafe {
        NotifyRouteChange2(
            AF_UNSPEC,
            Some(on_route_change),
            std::ptr::null(),
            false,
            &mut handle,
        )
    };
    if status != ERROR_SUCCESS {
        eprintln!("[网络] 注册路由变更通知失败: {:?}", status);
        return false;
    }
    ROUTE_HANDLE.store(handle.0 as isize, Ordering::Relaxed);
    true
}

/// 取消两份注册（进程退出前调用；不调也只是等系统收走）。
pub(crate) fn stop() {
    for slot in [&ADDRESS_HANDLE, &ROUTE_HANDLE] {
        let raw = slot.swap(0, Ordering::Relaxed);
        if raw != 0 {
            // 取消失败也只能这样：进程马上就退了，系统会收走剩下的注册。
            let _ = unsafe { CancelMibChangeNotify2(HANDLE(raw as *mut core::ffi::c_void)) };
        }
    }
}
