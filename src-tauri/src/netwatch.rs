//! 网络状态变化通知（全应用共用）。
//!
//! 职责只有两件：**发现「网络真的变了」**，然后通知订阅方。至于变完之后做什么
//! （VPN 重拨、界面提示）由订阅方决定，这个模块不碰业务。
//!
//! 为什么需要它：换 Wi-Fi / 拔网线之后，隧道里布下的路由是按旧网关算的，
//! openconnect 的 TCP 也绑在旧地址上，两边都不会自愈——界面还显示「已连接」，
//! 内网一个都打不开。
//!
//! 做法分平台：
//! - **Windows**：`NotifyUnicastIpAddressChange` 系统回调（事件驱动，不轮询）。
//!   回调跑在系统线程上，只允许把代号 +1，不能做重活。
//! - **macOS**：没有等价的轻量回调（SCDynamicStore 要额外 FFI），每 2 秒
//!   `getifaddrs` 取一次「接口名 + IPv4」指纹。纯系统调用，不起子进程。
//!
//! 关键约束：**隧道网卡的变化不算换网**。否则一连上 VPN，utun 拿到地址就会触发
//! 「网络已变化」→ 自动重拨 → 再触发……直接死循环。所以指纹只收物理网卡，
//! 隧道 / 虚拟网卡按名字前缀排除（见 [`is_virtual_link`]）。
//!
//! 「没网」单独处理：没有任何物理默认网关时判为离线，订阅方据此**不重拨**
//! （拨了也必然失败），等网络恢复后再由下一次变化触发。

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, Emitter};

/// 网络状态变化事件，payload 是 [`NetworkState`]。
pub const EVENT_CHANGED: &str = "network://changed";

/// 两次事件之间至少隔这么久（事件去抖后的稳定判定期）。
const SETTLE: Duration = Duration::from_millis(1200);

/// 主循环轮询变更代号的间隔：只是读一个原子量，代价可以忽略。
const TICK: Duration = Duration::from_millis(500);

/// 一次网络状态快照（只描述物理链路，不含隧道）。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct NetworkState {
    /// 有没有可用网络（有物理默认网关 + 至少一个物理 IPv4）
    pub online: bool,
    /// 物理默认网关
    pub gateway: String,
    /// 物理默认出口网卡名
    pub interface: String,
    /// 物理网卡上的 IPv4（排序后）
    pub addresses: Vec<String>,
}

impl NetworkState {
    /// 只比「换网真正会变」的字段：网关、出口网卡、物理地址集合、在线状态。
    ///
    /// 不比顺序、不比 MAC、不比 MTU —— 那些变化（DHCP 续约、驱动重载）不该触发重拨。
    pub fn differs_from(&self, other: &NetworkState) -> bool {
        self.online != other.online
            || self.gateway != other.gateway
            || self.interface != other.interface
            || self.addresses != other.addresses
    }
}

/// 这块网卡是不是隧道 / 虚拟网卡。
///
/// 判定按名字前缀（小写比较），覆盖 macOS 与 Windows 上常见的隧道、虚拟机网桥、
/// 以及本程序自己建的 tun 设备。**宁可多排除**：漏排一个隧道设备就会变成
/// 「一连接就自动重拨」的死循环，而多排一个普通网卡最多是漏报一次换网
/// （还有网关变化兜底）。
pub fn is_virtual_link(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    const PREFIXES: [&str; 22] = [
        "utun",       // macOS VPN 隧道
        "ipsec",      // macOS IPSec
        "ppp",        // 拨号 / 部分 VPN
        "tun",        // 通用 tun（含本程序自建）
        "tap",        // 通用 tap
        "gif",        // macOS IPv6-in-IPv4
        "stf",        // macOS 6to4
        "bridge",     // macOS 虚拟机网桥
        "awdl",       // macOS AirDrop / AirPlay
        "llw",        // macOS 低延迟无线
        "anpi",       // macOS 内置配件网卡（无 IP 时也会出现）
        "ap1",        // macOS Internet 共享
        "lo",         // 回环（lo0 / loopback）
        "vethernet",  // Windows Hyper-V
        "hyper-v",    // Windows Hyper-V
        "wsl",        // Windows WSL
        "tailscale",  // 常见第三方隧道
        "wireguard",  // 常见第三方隧道
        "zerotier",   // 常见第三方隧道
        "docker",     // Windows 容器
        "vmware",     // 虚拟机网卡
        "virtualbox", // 虚拟机网卡
    ];
    PREFIXES.iter().any(|prefix| lower.starts_with(prefix))
}

/// 驱动描述看起来像虚拟网卡吗。
///
/// Windows 上网卡别名可以被用户随便改（现场有把 VPN 虚拟网卡改名成「以太网 2」的），
/// 但驱动描述改不了，所以名字之外还要看它。
fn is_virtual_description(description: &str) -> bool {
    let lower = description.to_ascii_lowercase();
    [
        "virtual",
        "miniport",
        "tap-windows",
        "openvpn",
        "anyconnect",
        "wireguard",
        "tailscale",
        "zerotier",
        "hyper-v",
        "vmware",
        "virtualbox",
        "loopback",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

/// 从「网卡名 + 驱动描述 + 地址列表」里挑出物理网卡上的 IPv4。
///
/// 只做纯字符串处理，方便单测：调用方把系统里的接口列表喂进来即可。
pub fn physical_addresses<'a, I>(links: I) -> Vec<String>
where
    I: IntoIterator<Item = (&'a str, &'a str, &'a [String])>,
{
    let mut out: Vec<String> = Vec::new();
    for (name, description, addresses) in links {
        if is_virtual_link(name) || is_virtual_description(description) {
            continue;
        }
        for address in addresses {
            let Ok(ip) = address.parse::<std::net::Ipv4Addr>() else {
                continue;
            };
            // 169.254/16 是 DHCP 失败时的自分配地址，fe80 同理：都不算出网能力
            if ip.is_loopback() || ip.is_link_local() || ip.is_unspecified() {
                continue;
            }
            let text = ip.to_string();
            if !out.contains(&text) {
                out.push(text);
            }
        }
    }
    out.sort();
    out
}

/// 采集当前网络状态。
///
/// 只有在这台机器上「信号真的变了」时才会被调用（一次几十毫秒到 Windows 上
/// 一两秒的 PowerShell），不在热路径上。
pub fn current_state() -> NetworkState {
    let (interfaces, routes, metrics) = crate::vpn::netquery::capture();
    let mut state = NetworkState::default();
    if let Some(physical) = crate::vpn::route::pick_physical_default(&routes, &metrics) {
        state.gateway = physical.next_hop.clone();
        state.interface = physical.alias.clone();
    }
    // 接口列表是「一行一个地址」，这里按网卡归组再交给纯函数过滤。
    let mut grouped: std::collections::BTreeMap<(String, String), Vec<String>> =
        std::collections::BTreeMap::new();
    for info in interfaces {
        grouped
            .entry((info.alias, info.description))
            .or_default()
            .push(info.ip);
    }
    state.addresses = physical_addresses(grouped.iter().map(|((name, description), addrs)| {
        (name.as_str(), description.as_str(), addrs.as_slice())
    }));
    state.online = !state.gateway.is_empty() && !state.addresses.is_empty();
    state
}

// ============================ 平台信号 ============================
//
// 两个平台都只做一件事：把 [`GENERATION`] +1。真正的判定在主循环里做，
// 这样回调 / 轮询线程永远不做重活。

#[cfg(any(target_os = "windows", target_os = "macos"))]
static GENERATION: AtomicU64 = AtomicU64::new(0);

#[cfg(any(target_os = "windows", target_os = "macos"))]
fn generation() -> u64 {
    GENERATION.load(Ordering::Relaxed)
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn generation() -> u64 {
    0
}

/// 注册平台变更信号；这个平台没有实现时返回 `false`（订阅方退化成手动检查）。
#[cfg(target_os = "windows")]
fn spawn_signal() -> bool {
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
        GENERATION.fetch_add(1, Ordering::Relaxed);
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

/// macOS 的变更信号：后台线程轮询 `getifaddrs` 的「接口名 + IPv4」指纹。
#[cfg(target_os = "macos")]
fn spawn_signal() -> bool {
    std::thread::Builder::new()
        .name("netwatch-signal".to_string())
        .spawn(|| {
            let mut last = macos_interface_fingerprint();
            loop {
                std::thread::sleep(Duration::from_secs(2));
                let current = macos_interface_fingerprint();
                if current != last {
                    last = current;
                    GENERATION.fetch_add(1, Ordering::Relaxed);
                }
            }
        })
        .is_ok()
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn spawn_signal() -> bool {
    false
}

/// 当前所有网卡的「接口名|IPv4」指纹（排序后拼接）。
///
/// 这里**不排除隧道网卡**：它的上下线确实是一次「地址表变化」，让代号 +1 后
/// 由主循环用 [`current_state`]（只收物理网卡）判断要不要真的通知订阅方。
/// 回调线程里做这种过滤等于做重活，得不偿失。
#[cfg(target_os = "macos")]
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

// ============================ 对外入口 ============================

/// 启动网络变化监听：变化时发 [`EVENT_CHANGED`]，并调用 `on_change`。
///
/// `on_change` 在主循环线程里执行，允许做耗时操作（会阻塞后续事件判定，
/// 这正是想要的：前一次处理没完就别再叠一次）。
pub fn start(app: AppHandle, on_change: impl Fn(&NetworkState) + Send + 'static) {
    // 平台信号只注册一次；重复调用 start（理论上不会）也不会叠加线程。
    static SIGNAL_STARTED: OnceLock<bool> = OnceLock::new();
    let signal = *SIGNAL_STARTED.get_or_init(spawn_signal);

    std::thread::Builder::new()
        .name("netwatch".to_string())
        .spawn(move || {
            // 没有平台信号时不做任何事：保留手动「检查网络」这条路。
            if !signal {
                return;
            }
            let mut last = current_state();
            let mut handled = generation();
            loop {
                std::thread::sleep(TICK);
                let now = generation();
                if now == handled {
                    continue;
                }
                // 去抖：换网时事件会连着来好几条（旧地址删除、新地址加入、DHCP 续约），
                // 等安静下来再判定，避免拿「半配好」的状态去重拨。
                std::thread::sleep(SETTLE);
                handled = generation();

                let state = current_state();
                if !state.differs_from(&last) {
                    // 隧道网卡上下线、地址续约都会走到这里：不算换网，什么都不做。
                    last = state;
                    continue;
                }
                last = state.clone();
                let _ = app.emit(EVENT_CHANGED, &state);
                on_change(&state);
            }
        })
        .ok();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(gateway: &str, interface: &str, addresses: &[&str]) -> NetworkState {
        NetworkState {
            online: !gateway.is_empty() && !addresses.is_empty(),
            gateway: gateway.to_string(),
            interface: interface.to_string(),
            addresses: addresses.iter().map(|item| item.to_string()).collect(),
        }
    }

    /// 测试用：把 `(网卡, 描述, 地址...)` 摊平成 `physical_addresses` 要的形状。
    fn physical(list: &[(&str, &str, &[&str])]) -> Vec<String> {
        let owned: Vec<(String, String, Vec<String>)> = list
            .iter()
            .map(|(name, description, addrs)| {
                (
                    name.to_string(),
                    description.to_string(),
                    addrs.iter().map(|item| item.to_string()).collect(),
                )
            })
            .collect();
        physical_addresses(
            owned
                .iter()
                .map(|(name, description, addrs)| {
                    (name.as_str(), description.as_str(), addrs.as_slice())
                })
                .collect::<Vec<_>>(),
        )
    }

    /// 隧道 / 虚拟网卡必须排除，否则 VPN 一连上就会触发「网络已变化」→ 重拨死循环。
    #[test]
    fn virtual_links_are_ignored() {
        for name in [
            "utun4", "tun0", "tap1", "ipsec0", "ppp0", "bridge0", "awdl0", "llw0", "anpi1",
            "ap1", "lo0", "vEthernet (Default Switch)", "Hyper-V Virtual Ethernet Adapter",
            "Tailscale", "WireGuard", "docker0",
        ] {
            assert!(is_virtual_link(name), "{name} 应判为虚拟网卡");
        }
        for name in ["en0", "en1", "eth0", "WLAN", "以太网", "Ethernet 2"] {
            assert!(!is_virtual_link(name), "{name} 应判为物理网卡");
        }
    }

    /// 只收物理网卡上的可用 IPv4：隧道地址、回环、169.254 都不算。
    #[test]
    fn physical_addresses_skip_tunnel_and_link_local() {
        let got = physical(&[
            ("en0", "Broadcom Wi-Fi", &["192.168.1.120"]),
            ("utun4", "", &["192.168.137.39"]),
            ("lo0", "", &["127.0.0.1"]),
            ("en1", "USB Ethernet", &["169.254.10.20"]),
            // 别名被改成普通名字的 VPN 虚拟网卡：靠驱动描述排掉
            (
                "以太网 2",
                "Cisco AnyConnect Secure Mobility Client Virtual Miniport Adapter",
                &["10.8.0.6"],
            ),
        ]);
        assert_eq!(got, vec!["192.168.1.120".to_string()]);
    }

    /// 同一批地址只是顺序不同，不算变化。
    #[test]
    fn address_order_does_not_matter() {
        let a = physical(&[
            ("en0", "Wi-Fi", &["10.0.0.2"]),
            ("en1", "USB", &["192.168.1.5"]),
        ]);
        let b = physical(&[
            ("en1", "USB", &["192.168.1.5"]),
            ("en0", "Wi-Fi", &["10.0.0.2"]),
        ]);
        assert_eq!(a, b);
    }

    /// 换 Wi-Fi：网关变了必须判为变化。
    #[test]
    fn gateway_change_is_a_change() {
        let before = state("192.168.1.1", "en0", &["192.168.1.120"]);
        let after = state("10.51.32.178", "en0", &["10.51.32.231"]);
        assert!(after.differs_from(&before));
    }

    /// 同一张网卡、同一个网关，地址续约没变：不算换网。
    #[test]
    fn identical_state_is_not_a_change() {
        let before = state("192.168.1.1", "en0", &["192.168.1.120"]);
        assert!(!before.differs_from(&before));
    }

    /// 断网 / 恢复必须能识别：离线时订阅方不能重拨。
    #[test]
    fn losing_the_network_is_a_change() {
        let online = state("192.168.1.1", "en0", &["192.168.1.120"]);
        let offline = NetworkState::default();
        assert!(!offline.online);
        assert!(offline.differs_from(&online));
        assert!(online.differs_from(&offline));
    }

    /// 只有网关没有地址（或反过来）都不算出网。
    #[test]
    fn online_requires_both_gateway_and_address() {
        assert!(!state("", "en0", &["192.168.1.120"]).online);
        assert!(!state("192.168.1.1", "en0", &[]).online);
        assert!(state("192.168.1.1", "en0", &["192.168.1.120"]).online);
    }
}
