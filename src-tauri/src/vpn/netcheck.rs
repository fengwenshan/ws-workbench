//! 「检查网络」的判定：连接时基线 vs 当前出口、隧道探活、要不要重拨。
//!
//! 平台无关：比对只看快照字段，探活是一次普通 TCP 连接，两端实现一致。
//! 判定放在这里而不是 `worker.rs`：worker 只负责跑隧道，判定由主进程在命令里
//! 同步执行（`commands::vpn_check_network`），这里只放能单测的纯逻辑。

use super::models::NetworkSnapshot;

/// 出口是否相对基线发生了变化。
///
/// 判据与原来 worker 里的换网比对一致：网关变了，或者两块快照都拿得到接口索引
/// 且不同。macOS 的接口索引恒为 0（`netstat` 那侧没有该字段），所以 mac 上实际
/// 只看网关 —— 同名 Wi-Fi 换 AP 这类「网关没变但链路断了」的情况由探活兜底。
pub fn baseline_changed(before: &NetworkSnapshot, after: &NetworkSnapshot) -> bool {
    if before.default_gateway.is_empty() && after.default_gateway.is_empty() {
        return false;
    }
    if before.default_gateway != after.default_gateway {
        return true;
    }
    if before.default_if_index != 0
        && after.default_if_index != 0
        && before.default_if_index != after.default_if_index
    {
        return true;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot(alias: &str, gateway: &str, index: u32) -> NetworkSnapshot {
        NetworkSnapshot {
            default_gateway: gateway.to_string(),
            default_if_index: index,
            default_if_alias: alias.to_string(),
            local_subnets: vec![],
        }
    }

    /// 换 Wi-Fi：新网段对应新网关，必须判定为「出口变了」。
    #[test]
    fn switching_wifi_network_is_detected() {
        let before = snapshot("WLAN", "192.168.1.1", 12);
        let after = snapshot("WLAN", "10.0.0.1", 12);
        assert!(baseline_changed(&before, &after), "网关变了就是换网");
    }

    /// 同一网关换到了另一块网卡（有线插上、Wi-Fi 退居备用）也算换网。
    #[test]
    fn switching_interface_with_same_gateway_is_detected() {
        let before = snapshot("WLAN", "192.168.1.1", 12);
        let after = snapshot("以太网", "192.168.1.1", 7);
        assert!(baseline_changed(&before, &after));
    }

    /// 隧道网卡自己上下线、DHCP 续租不改默认出口。
    #[test]
    fn tunnel_churn_is_not_a_network_switch() {
        let same = snapshot("WLAN", "192.168.1.1", 12);
        assert!(!baseline_changed(&same, &same));
        // macOS 没有接口索引（恒为 0），网关没变就不算换网
        let mac_before = snapshot("en0", "192.168.1.1", 0);
        let mac_after = snapshot("en0", "192.168.1.1", 0);
        assert!(!baseline_changed(&mac_before, &mac_after));
    }

    /// 两份快照都没拿到物理默认出口时，空网关不应被当成「变了」。
    #[test]
    fn missing_gateway_on_both_sides_is_not_a_change() {
        let before = NetworkSnapshot::default();
        let after = NetworkSnapshot::default();
        assert!(!baseline_changed(&before, &after));
    }
}
