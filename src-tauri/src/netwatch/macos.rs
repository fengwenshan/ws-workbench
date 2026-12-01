//! macOS：定时轮询 `getifaddrs` 的「接口名 + IPv4」指纹。
//!
//! 为什么不用 SCDynamicStore：要多引一层 SystemConfiguration 的 FFI，收益只是把
//! 2 秒延迟变成事件驱动；而轮询本身是纯系统调用，不起子进程，代价可以忽略。

use std::time::Duration;

use super::bump_generation;

pub(crate) fn spawn_signal() -> bool {
    std::thread::Builder::new()
        .name("netwatch-signal".to_string())
        .spawn(|| {
            let mut last = macos_interface_fingerprint();
            loop {
                std::thread::sleep(Duration::from_secs(2));
                let current = macos_interface_fingerprint();
                if current != last {
                    last = current;
                    bump_generation();
                }
            }
        })
        .is_ok()
}


/// 当前所有网卡的「接口名|IPv4」指纹（排序后拼接）。
///
/// 这里**不排除隧道网卡**：它的上下线确实是一次「地址表变化」，让代号 +1 后
/// 由主循环用 [`current_state`]（只收物理网卡）判断要不要真的通知订阅方。
/// 回调线程里做这种过滤等于做重活，得不偿失。
fn macos_interface_fingerprint() -> String {
    use std::ffi::CStr;
    use std::net::Ipv4Addr;

    let mut entries: Vec<String> = Vec::new();
    unsafe {
        let mut list: *mut libc::ifaddrs = std::ptr::null_mut();
        if libc::getifaddrs(&mut list) != 0 {
            return String::new();
        }
        let mut cursor = list;
        while !cursor.is_null() {
            let item = &*cursor;
            if !item.ifa_addr.is_null() && (*item.ifa_addr).sa_family as i32 == libc::AF_INET {
                let addr = &*(item.ifa_addr as *const libc::sockaddr_in);
                let ip = Ipv4Addr::from(u32::from_be(addr.sin_addr.s_addr));
                let name = if item.ifa_name.is_null() {
                    String::new()
                } else {
                    CStr::from_ptr(item.ifa_name).to_string_lossy().into_owned()
                };
                entries.push(format!("{name}|{ip}"));
            }
            cursor = item.ifa_next;
        }
        libc::freeifaddrs(list);
    }
    entries.sort();
    entries.join(",")
}
