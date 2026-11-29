//! 「检查网络」的判定：连接时基线 vs 当前出口、隧道探活、要不要重拨。
//!
//! 平台无关：比对只看快照字段，探活是一次普通 TCP 连接，两端实现一致。
//! 判定放在这里而不是 `worker.rs`：worker 只负责跑隧道，判定由主进程在命令里
//! 同步执行（`commands::vpn_check_network`），这里只放能单测的纯逻辑。

use super::models::NetworkSnapshot;
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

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

/// 探活结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProbeOutcome {
    /// TCP 连上了：隧道链路可用
    Reachable,
    /// 连不上或超时：隧道多半已经死了
    Unreachable,
    /// 域名解析不出来：结果未知，不据此重拨
    Unresolved,
}

/// 对这次连接实际使用的 server（形如 `vpn.example.com:1218`）做一次 TCP 探活。
pub fn probe_server(server: &str, timeout: Duration) -> ProbeOutcome {
    let Ok(mut addrs) = server.to_socket_addrs() else {
        return ProbeOutcome::Unresolved;
    };
    let Some(addr) = addrs.next() else {
        return ProbeOutcome::Unresolved;
    };
    match TcpStream::connect_timeout(&addr, timeout) {
        Ok(_) => ProbeOutcome::Reachable,
        Err(_) => ProbeOutcome::Unreachable,
    }
}

/// 判定要不要拨号，并给一句用于日志的说明。
///
/// `probe` 为 `None` 有两种含义：网络已经变了（不必探），或者拿不到服务端地址。
/// 前者由 `changed` 区分，后者落到「缺少服务端地址」这条分支，不会误重拨。
pub fn decide(changed: bool, probe: Option<ProbeOutcome>) -> (bool, &'static str) {
    if changed {
        return (true, "网络出口已变化");
    }
    match probe {
        Some(ProbeOutcome::Unreachable) => (true, "隧道探活失败"),
        Some(ProbeOutcome::Unresolved) => (false, "服务端域名解析失败，结果未知，不重拨"),
        Some(ProbeOutcome::Reachable) => (false, "网络未变化，隧道正常"),
        None => (false, "缺少服务端地址，跳过探活"),
    }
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

    /// 隧道网卡自己上下线、DHCP 续租不改默认出口：别名与直连网段不参与比对。
    #[test]
    fn tunnel_churn_is_not_a_network_switch() {
        let mut same = snapshot("WLAN", "192.168.1.1", 12);
        same.local_subnets = vec!["192.168.1.0/24".to_string()];
        assert!(!baseline_changed(&same, &same));

        let mut churned = same.clone();
        churned.default_if_alias = "WLAN 2".to_string();
        churned.local_subnets = vec!["10.1.0.0/16".to_string()];
        assert!(
            !baseline_changed(&same, &churned),
            "别名与直连网段不参与出口判定"
        );
    }

    /// 接口索引的单侧 0 不构成变化：macOS 恒为 0，守卫要求两边都非零才比对。
    #[test]
    fn index_zero_on_one_side_alone_is_not_a_change() {
        let before = snapshot("WLAN", "192.168.1.1", 12);
        let after = snapshot("WLAN", "192.168.1.1", 0);
        assert!(
            !baseline_changed(&before, &after),
            "单侧索引为 0 时不能据此判定出口变化"
        );
    }

    /// 两份快照都没拿到物理默认出口时，空网关不应被当成「变了」。
    #[test]
    fn missing_gateway_on_both_sides_is_not_a_change() {
        let before = NetworkSnapshot::default();
        let after = NetworkSnapshot::default();
        assert!(!baseline_changed(&before, &after));
    }

    #[test]
    fn decide_always_redials_when_network_changed() {
        assert_eq!(decide(true, None), (true, "网络出口已变化"));
    }

    #[test]
    fn decide_redials_when_probe_fails() {
        assert_eq!(decide(false, Some(ProbeOutcome::Unreachable)).0, true);
    }

    #[test]
    fn decide_does_nothing_when_probe_ok() {
        assert_eq!(decide(false, Some(ProbeOutcome::Reachable)).0, false);
    }

    #[test]
    fn decide_stays_quiet_when_probe_unresolved() {
        assert_eq!(
            decide(false, Some(ProbeOutcome::Unresolved)).0,
            false,
            "解析失败属于结果未知，不能据此重拨"
        );
    }

    /// 探活：本地起一个监听就算通；关掉之后同一个端口必然连不上。
    #[test]
    fn probe_reports_reachable_and_unreachable() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        assert_eq!(
            probe_server(&addr, Duration::from_millis(500)),
            ProbeOutcome::Reachable
        );
        drop(listener);
        assert_eq!(
            probe_server(&addr, Duration::from_millis(500)),
            ProbeOutcome::Unreachable
        );
    }

    /// 域名解析不出来时不能报「不通」，否则 DNS 抖动会触发无谓重拨。
    #[test]
    fn probe_reports_unresolved_for_bad_host() {
        assert_eq!(
            probe_server("nonexistent.invalid:443", Duration::from_millis(300)),
            ProbeOutcome::Unresolved
        );
    }
}
