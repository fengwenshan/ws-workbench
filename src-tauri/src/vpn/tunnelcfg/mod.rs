//! 隧道接口配置的平台门面：接口地址、MTU、以及到 VPN 服务器本身的防环主机路由。
//!
//! 这三件事原来写在 vpnc 脚本里，各起一个进程（`netsh` 两次 + `route` 一次，实机
//! 0.83 秒），全部串在「点连接到能用」的路上。现在脚本只把参数回报给 worker，
//! 配置本身按平台实现：
//!
//! - Windows：Win32 直接改接口表（毫秒级），失败退回脚本当初那几条命令行；
//! - macOS：底层的 vpnc shell 脚本用 `ifconfig` 就地配置，本来就是毫秒级，这里空实现。
//!
//! 数据模型 [`TunnelConfig`] 是平台无关的（纯数据），两边共用。

/// 一次连接要配置到接口上的参数，全部来自服务端下发 + 连接前的网络快照。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TunnelConfig {
    /// 隧道接口索引（Windows 用来定位网卡；macOS 为 0）
    pub if_index: u32,
    /// 隧道接口名（Windows 是 Wintun 适配器名）
    pub alias: String,
    /// 隧道内网地址，点分十进制
    pub ip: String,
    /// 子网掩码，点分十进制
    pub mask: String,
    /// MTU（服务端没给就是 0，表示不改）
    pub mtu: u32,
    /// VPN 服务器公网地址（要加一条经物理网关的主机路由，防止隧道自己抓自己）
    pub server_ip: String,
    /// 物理网关（主机路由的下一跳）
    pub server_gateway: String,
    /// 物理接口索引（主机路由挂在哪张网卡上）
    pub server_if_index: u32,
}

/// 点分十进制掩码 → 前缀长度。非连续掩码或解析失败返回 `None`。
///
/// 放在门面里而不是平台文件里：这是纯计算，两个平台都要用它（Windows 的
/// `CreateUnicastIpAddressEntry` 要前缀长度，macOS 打印日志用得上）。
pub fn prefix_len_from_mask(mask: &str) -> Option<u8> {
    let mut parts = mask.split('.');
    let mut bits = 0usize;
    let mut seen_zero = false;
    for _ in 0..4 {
        let octet: u8 = parts.next()?.trim().parse().ok()?;
        for shift in (0..8).rev() {
            if octet & (1 << shift) != 0 {
                if seen_zero {
                    return None; // 1 里夹 0：不是连续掩码
                }
                bits += 1;
            } else {
                seen_zero = true;
            }
        }
    }
    if parts.next().is_some() || bits == 0 || bits > 32 {
        return None;
    }
    Some(bits as u8)
}

#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "windows")]
pub use windows::configure;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::configure;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mask_becomes_prefix_length() {
        assert_eq!(prefix_len_from_mask("255.255.255.0"), Some(24));
        assert_eq!(prefix_len_from_mask("255.255.252.0"), Some(22));
        assert_eq!(prefix_len_from_mask("255.255.255.255"), Some(32));
        assert_eq!(prefix_len_from_mask("0.0.0.0"), None);
        assert_eq!(prefix_len_from_mask("255.0.255.0"), None, "非连续掩码不算");
        assert_eq!(prefix_len_from_mask("255.255.255"), None);
        assert_eq!(prefix_len_from_mask(""), None);
        assert_eq!(prefix_len_from_mask("255.255.255.256"), None);
    }

    #[test]
    fn default_config_is_inert() {
        // 全默认时各平台实现都应该直接返回成功（没参数就不动系统）
        let cfg = TunnelConfig::default();
        assert_eq!(cfg.if_index, 0);
        assert!(cfg.ip.is_empty());
    }
}
