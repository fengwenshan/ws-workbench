//! 设备身份：主物理网卡的 MAC 地址。
//!
//! 设计文档：`docs/superpowers/specs/2026-11-16-lan-share-chat-redesign.md` §3。
//!
//! 为什么用 MAC：随机 UUID 会随重装 / 清配置变化，IP 又会随 DHCP / VPN 变化，
//! 物理网卡地址是局域网内最稳定的「这台机器是谁」的标识。取不到时调用方回退
//! 到持久化指纹（旧 UUID），保证身份不会变成空串。
//!
//! 只做纯函数挑选，网络信息仍由 [`crate::netinfo::NetworkInfo`] 提供，方便单测
//! 用假网卡列表覆盖各种平台命名。

use crate::netinfo::NetworkInterface;

/// 虚拟 / 隧道 / 容器网卡名字前缀或片段：这些网卡的 MAC 不是物理网卡地址，
/// 而且会随 VPN、虚拟机、Docker 启停变化，不能用来认机器。
const VIRTUAL_PREFIXES: &[&str] = &[
    "utun", "tun", "tap", "awdl", "llw", "bridge", "vmnet", "vmenet", "veth", "docker", "br-",
    "tailscale", "zerotier", "wsl", "vethernet", "hyper-v", "virtualbox", "loopback", "lo0", "lo",
    // Apple Silicon 的内部口与访达热点口：有 MAC，但不是「这台机器」的网卡
    "anpi", "nan", "ap",
];

/// 常见物理网卡名（越靠前越优先）：macOS `en0`、Windows「以太网 / WLAN」、Linux `eth0` / `wlan0`。
const PHYSICAL_PREFIXES: &[&str] = &["en", "eth", "wlan", "wl", "enp", "eno", "ens", "em"];

/// 当前机器的主物理网卡 MAC（大写冒号分隔）。读不到网卡 / 全是虚拟网卡时返回 None。
///
/// 先按「有地址的网卡」挑；挑不到（典型场景：应用启动早于 Wi-Fi 拿到 IPv4）再用
/// [`crate::netinfo::NetworkInfo::current_including_addressless`] 兜底，让 en0 在没有
/// IP 的瞬间也能贡献 MAC —— 否则身份会一直停在历史占位值上。
pub(crate) fn primary_mac() -> Option<String> {
    if let Ok(info) = crate::netinfo::NetworkInfo::current() {
        if let Some(mac) = pick_primary_mac(&info.interfaces) {
            return Some(mac);
        }
    }
    let info = crate::netinfo::NetworkInfo::current_including_addressless().ok()?;
    pick_primary_mac(&info.interfaces)
}

/// 从网卡列表里挑主物理网卡 MAC（纯函数，便于测试）。
///
/// 规则：
/// 1. 先过滤虚拟网卡、没有 MAC 的网卡、以及非正常 MAC；
/// 2. 有 IPv4 地址的优先（没 IP 的网卡可能是没插网线的备用口）；
/// 3. 再按常见物理网卡名 / 接口名排序，保证同一台机器每次挑到同一块网卡。
pub(crate) fn pick_primary_mac(interfaces: &[NetworkInterface]) -> Option<String> {
    interfaces
        .iter()
        .filter_map(|interface| {
            if is_virtual_interface(&interface.name) {
                return None;
            }
            let mac = normalize_mac(interface.mac.as_deref()?)?;
            let has_ipv4 = interface
                .addresses
                .iter()
                .any(|address| address.family.eq_ignore_ascii_case("ipv4"));
            let name_rank = physical_name_rank(&interface.name);
            Some(((if has_ipv4 { 0 } else { 1 }, name_rank, interface.name.clone()), mac))
        })
        .min_by(|a, b| a.0.cmp(&b.0))
        .map(|(_, mac)| mac)
}

/// 规范化 MAC：接受 `aa:bb:cc:dd:ee:ff` / `AA-BB-...` / 无分隔 12 位十六进制，
/// 统一成大写冒号分隔；全 0 或长度不对返回 None。
pub(crate) fn normalize_mac(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let compact: String = trimmed
        .chars()
        .filter(|ch| *ch != ':' && *ch != '-' && *ch != '.')
        .collect();
    if compact.len() != 12 || !compact.chars().all(|ch| ch.is_ascii_hexdigit()) {
        return None;
    }
    let compact = compact.to_ascii_uppercase();
    let bytes: Vec<&str> = (0..6).map(|index| &compact[index * 2..index * 2 + 2]).collect();
    // `02:00:00:00:00:00`（以及全 0）是驱动还没拿到地址时的占位 MAC，不是一块真实网卡：
    // 拿它当身份会让同镜像的机器互相撞 ID。
    //
    // 只认这个精确形态，不能按「后 5 字节全 0」一刀切 —— Parallels 的第一块虚拟网卡
    // 正好是 `00:1C:42:00:00:00`，那是真实（且需要保留）的地址。
    let tail_zero = bytes[1..].iter().all(|byte| *byte == "00");
    if tail_zero && (bytes[0] == "00" || bytes[0] == "02") {
        return None;
    }
    Some(bytes.join(":"))
}

/// 形如 MAC、但后 5 字节全 0 的占位值（如历史遗留的 `02:00:00:00:00:00`）。
///
/// 用来判断已持久化的指纹还能不能当身份：能解析成 MAC 却被 [`normalize_mac`] 拒绝，
/// 就是占位值。
pub(crate) fn is_placeholder_mac(value: &str) -> bool {
    let trimmed = value.trim();
    let compact: String = trimmed
        .chars()
        .filter(|ch| *ch != ':' && *ch != '-' && *ch != '.')
        .collect();
    compact.len() == 12
        && compact.chars().all(|ch| ch.is_ascii_hexdigit())
        && normalize_mac(trimmed).is_none()
}

fn is_virtual_interface(name: &str) -> bool {
    let name = name.trim().to_ascii_lowercase();
    if name.is_empty() {
        return true;
    }
    VIRTUAL_PREFIXES
        .iter()
        .any(|prefix| name.starts_with(prefix) || name.contains(prefix))
}

/// 物理网卡名排序权重：越小越优先
fn physical_name_rank(name: &str) -> usize {
    let name = name.trim().to_ascii_lowercase();
    if name == "en0" || name == "eth0" || name == "wlan0" {
        return 0;
    }
    if PHYSICAL_PREFIXES.iter().any(|prefix| name.starts_with(prefix)) {
        return 1;
    }
    if name.contains("以太网") || name.contains("wi-fi") || name.contains("wifi") || name.contains("wlan")
    {
        return 2;
    }
    3
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::netinfo::NetworkAddress;

    fn iface(name: &str, mac: Option<&str>, ipv4: Option<&str>) -> NetworkInterface {
        NetworkInterface {
            name: name.to_string(),
            mac: mac.map(str::to_string),
            addresses: ipv4
                .map(|ip| {
                    vec![NetworkAddress {
                        ip: ip.to_string(),
                        family: "IPv4".to_string(),
                        prefix: Some(24),
                    }]
                })
                .unwrap_or_default(),
        }
    }

    /// 真机冒烟：这台机器上取到的身份应该是一块真实网卡的 MAC（不是占位值）。
    /// `cargo test --lib identity -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn smoke_primary_mac() {
        let mac = primary_mac();
        println!("primary_mac = {mac:?}");
        let mac = mac.expect("实机应该能取到物理网卡 MAC");
        assert!(!is_placeholder_mac(&mac));
    }

    /// 占位 MAC（后 5 字节全 0）不能当身份：两台同镜像的机器会撞 ID。
    #[test]
    fn placeholder_macs_are_rejected() {
        assert_eq!(normalize_mac("02:00:00:00:00:00"), None);
        assert_eq!(normalize_mac("00:00:00:00:00:00"), None);
        // Parallels 的第一块虚拟网卡就是这个地址，必须保留
        assert_eq!(
            normalize_mac("00-1C-42-00-00-00").as_deref(),
            Some("00:1C:42:00:00:00")
        );
        assert!(!is_placeholder_mac("00:1C:42:00:00:00"));
        // 只有最后几个字节是 0、但不是整段占位：仍然是正常 MAC
        assert_eq!(
            normalize_mac("a4:83:e7:00:00:01").as_deref(),
            Some("A4:83:E7:00:00:01")
        );
        assert!(is_placeholder_mac("02:00:00:00:00:00"));
        assert!(is_placeholder_mac("020000000000"));
        // UUID / 正常 MAC 都不是占位值
        assert!(!is_placeholder_mac("b5028534-0a4c-4014-892d-88174f8b3437"));
        assert!(!is_placeholder_mac("62:AA:26:D2:4C:99"));
    }

    /// 启动早于 Wi-Fi 拿到 IPv4 时，en0 没有地址也必须能选出 MAC，
    /// 否则身份会一直停在旧值（现场：`02:00:00:00:00:00`）。
    #[test]
    fn picks_en0_even_without_ipv4() {
        let interfaces = vec![
            iface("en0", Some("BA:FF:88:5E:3A:A2"), None),
            iface("en4", Some("02:12:5D:7D:D1:A2"), None),
            iface("bridge100", Some("C2:C7:DB:80:96:64"), Some("10.211.55.2")),
        ];
        assert_eq!(pick_primary_mac(&interfaces).as_deref(), Some("BA:FF:88:5E:3A:A2"));
    }

    /// Parallels 的 `vmenet` / Apple 内部口不能被当成物理网卡。
    #[test]
    fn virtual_vmenet_and_internal_ports_are_ignored() {
        let interfaces = vec![
            iface("vmenet0", Some("5E:6C:1E:60:FA:D9"), Some("10.211.55.2")),
            iface("anpi0", Some("02:12:5D:7D:D1:C2"), Some("192.168.1.9")),
            iface("ap1", Some("0E:E7:C3:8C:DC:38"), Some("192.168.1.8")),
            iface("en0", Some("BA:FF:88:5E:3A:A2"), Some("192.168.1.116")),
        ];
        assert_eq!(pick_primary_mac(&interfaces).as_deref(), Some("BA:FF:88:5E:3A:A2"));
    }

    #[test]
    fn normalize_accepts_common_formats() {
        assert_eq!(
            normalize_mac("a4:83:e7:12:34:56").as_deref(),
            Some("A4:83:E7:12:34:56")
        );
        assert_eq!(
            normalize_mac("A4-83-E7-12-34-56").as_deref(),
            Some("A4:83:E7:12:34:56")
        );
        assert_eq!(
            normalize_mac("a483e7123456").as_deref(),
            Some("A4:83:E7:12:34:56")
        );
        assert_eq!(normalize_mac("00:00:00:00:00:00"), None);
        assert_eq!(normalize_mac("000000000000"), None);
        assert_eq!(normalize_mac(""), None);
        assert_eq!(normalize_mac("not-a-mac"), None);
        assert_eq!(normalize_mac("a4:83:e7:12:34"), None);
    }

    #[test]
    fn picks_physical_interface_with_ipv4() {
        let interfaces = vec![
            iface("utun3", Some("AA:BB:CC:DD:EE:01"), Some("10.8.0.6")),
            iface("awdl0", Some("AA:BB:CC:DD:EE:02"), None),
            iface("en1", Some("AA:BB:CC:DD:EE:03"), None),
            iface("en0", Some("A4:83:E7:12:34:56"), Some("192.168.1.110")),
        ];
        assert_eq!(pick_primary_mac(&interfaces).as_deref(), Some("A4:83:E7:12:34:56"));
    }

    #[test]
    fn prefers_known_physical_name_when_several_have_ip() {
        let interfaces = vec![
            iface("en7", Some("AA:BB:CC:DD:EE:07"), Some("192.168.1.7")),
            iface("en0", Some("AA:BB:CC:DD:EE:00"), Some("192.168.1.10")),
        ];
        assert_eq!(pick_primary_mac(&interfaces).as_deref(), Some("AA:BB:CC:DD:EE:00"));
    }

    #[test]
    fn falls_back_to_physical_without_ip() {
        let interfaces = vec![
            iface("docker0", Some("02:42:AC:11:00:02"), Some("172.17.0.1")),
            iface("en0", Some("A4:83:E7:12:34:56"), None),
        ];
        assert_eq!(pick_primary_mac(&interfaces).as_deref(), Some("A4:83:E7:12:34:56"));
    }

    #[test]
    fn returns_none_without_physical_mac() {
        let interfaces = vec![
            iface("utun0", Some("AA:BB:CC:DD:EE:01"), None),
            iface("llw0", Some("AA:BB:CC:DD:EE:02"), None),
            iface("lo0", None, Some("127.0.0.1")),
        ];
        assert_eq!(pick_primary_mac(&interfaces), None);
        assert_eq!(pick_primary_mac(&[]), None);
    }
}
