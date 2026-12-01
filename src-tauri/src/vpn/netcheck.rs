//! 「检查网络」的判定：连接时基线 vs 当前出口、隧道探活、要不要重拨。
//!
//! 平台无关：比对只看快照字段，探活是一次带总超时的 TCP 连接（域名解析 + 逐个
//! 地址尝试），两端实现一致。
//! 判定放在这里而不是 `worker.rs`：worker 只负责跑隧道，判定由主进程在命令里
//! 执行（`commands::vpn_check_network`，异步命令，不占界面线程）。
//!
//! 本模块以纯逻辑为主：`current_exit` 会读系统网络状态（不属于纯函数），仍放在
//! 这里是因为它只服务这一个判定。

use super::models::NetworkSnapshot;
use super::route;
use std::net::{Ipv4Addr, SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::mpsc;
use std::time::{Duration, Instant};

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
    /// 地址非法、解析不出来或解析超时：结果未知，不据此重拨
    Unresolved,
}

/// 一次探活的完整结果：结论 + 失败 / 未知时的上下文。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeReport {
    pub outcome: ProbeOutcome,
    /// 失败 / 未知时的上下文（写进日志）；成功时为空串
    pub detail: String,
}

impl ProbeReport {
    fn reachable() -> Self {
        Self {
            outcome: ProbeOutcome::Reachable,
            detail: String::new(),
        }
    }

    fn unreachable(detail: String) -> Self {
        Self {
            outcome: ProbeOutcome::Unreachable,
            detail,
        }
    }

    fn unresolved(detail: String) -> Self {
        Self {
            outcome: ProbeOutcome::Unresolved,
            detail,
        }
    }
}

/// 没写端口时用的默认端口，与 openconnect 一致。
const DEFAULT_PORT: u16 = 443;

/// 把配置里的服务器地址拆成 host + port：没写端口时按 443 处理（与 openconnect 一致）。
///
/// 不带方括号的裸 IPv6 整串当 host，避免 `rsplit_once(':')` 把地址尾巴误认成端口。
fn split_host_port(server: &str) -> Result<(String, u16), String> {
    let server = server.trim();
    if server.is_empty() {
        return Err("服务器地址为空".to_string());
    }
    if let Some(rest) = server.strip_prefix('[') {
        let Some((host, tail)) = rest.split_once(']') else {
            return Err(format!("服务器地址缺少右方括号：{server}"));
        };
        let host = host.trim();
        if host.is_empty() {
            return Err(format!("服务器地址缺少主机名：{server}"));
        }
        let port = match tail.strip_prefix(':') {
            Some(port) => parse_port(port.trim())?,
            None if tail.is_empty() => DEFAULT_PORT,
            None => return Err(format!("服务器地址格式非法：{server}")),
        };
        return Ok((host.to_string(), port));
    }
    // 裸 IPv6：出现多个冒号时不能按最后一个冒号切，整串当 host。
    if server.matches(':').count() > 1 {
        return Ok((server.to_string(), DEFAULT_PORT));
    }
    match server.split_once(':') {
        Some((host, port)) => {
            let host = host.trim();
            if host.is_empty() {
                return Err(format!("服务器地址缺少主机名：{server}"));
            }
            Ok((host.to_string(), parse_port(port.trim())?))
        }
        None => Ok((server.to_string(), DEFAULT_PORT)),
    }
}

fn parse_port(text: &str) -> Result<u16, String> {
    text.parse::<u16>()
        .map_err(|_| format!("端口不是合法数字：{text}"))
}

/// 当前物理默认出口。字段与连接时 `worker::take_snapshot` 写进 `status.snapshot`
/// 的那份一致，比对才有意义（只要网关 / 索引 / 别名，不需要直连网段）。
pub fn current_exit() -> NetworkSnapshot {
    let (_interfaces, routes, metrics) = super::netquery::capture();
    let mut snapshot = NetworkSnapshot::default();
    if let Some(physical) = route::pick_physical_default(&routes, &metrics) {
        route::apply_physical_exit(&mut snapshot, &physical);
    }
    snapshot
}

/// 通过隧道向 VPN DNS 发一条 A 查询，验证「隧道真的能把包送出去」。
///
/// 为什么不能只探服务器端口：`vpn.risencn.com:1218` 从物理网络也能连上，
/// 合盖唤醒 / 同名 AP / 服务端静默踢线时隧道已经半死，TCP 探活照样通，
/// 结果就是「判正常、不重拨」，而这恰恰是最需要重拨的场景。
/// VPN DNS 的 `/32` 是装进隧道的，查询走隧道；隧道死了就收不到应答。
pub fn probe_tunnel_dns(server: &str, timeout: Duration) -> ProbeOutcome {
    use std::net::UdpSocket;

    let Ok(ip) = server.trim().parse::<Ipv4Addr>() else {
        return ProbeOutcome::Unresolved;
    };
    let Ok(socket) = UdpSocket::bind("0.0.0.0:0") else {
        return ProbeOutcome::Unresolved;
    };
    let _ = socket.set_read_timeout(Some(timeout));
    let id = std::process::id() as u16 ^ 0x5A5A;
    let Some(query) = super::dns_client::build_query("www.example.com", id) else {
        return ProbeOutcome::Unresolved;
    };
    if socket.send_to(&query, (ip, 53)).is_err() {
        return ProbeOutcome::Unreachable;
    }
    let mut buf = [0u8; 1500];
    let deadline = std::time::Instant::now() + timeout;
    loop {
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        if remaining.is_zero() {
            return ProbeOutcome::Unreachable;
        }
        let _ = socket.set_read_timeout(Some(remaining));
        match socket.recv_from(&mut buf) {
            Ok((len, _)) if super::dns_client::is_response_to(&buf[..len], id) => {
                return ProbeOutcome::Reachable;
            }
            Ok(_) => continue,
            Err(_) => return ProbeOutcome::Unreachable,
        }
    }
}

/// 对这次连接实际使用的 server（形如 `vpn.example.com:1218`）做一次 TCP 探活。
///
/// `timeout` 是整次探活的预算：域名解析与逐个地址的连接都算在内。
/// 解析出多个地址时逐个尝试，任意一个连上即可用：v6-first 的机器上第一个地址
/// 可能只是本机没有 v6 出口，不能因此把健康的 v4 隧道判死。
pub fn probe_server(server: &str, timeout: Duration) -> ProbeReport {
    let (host, port) = match split_host_port(server) {
        Ok(pair) => pair,
        Err(detail) => return ProbeReport::unresolved(detail),
    };
    let deadline = Instant::now() + timeout;

    // 域名解析可能卡在坏掉的 resolver 上（睡醒后恢复网络正是这种时候），
    // 放到独立线程里等，保证整次探活不超出 timeout。
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let resolved = (host.as_str(), port)
            .to_socket_addrs()
            .map(|addrs| addrs.collect::<Vec<SocketAddr>>());
        let _ = tx.send(resolved);
    });

    let budget = deadline.saturating_duration_since(Instant::now());
    let addrs = match rx.recv_timeout(budget) {
        Ok(Ok(addrs)) => addrs,
        Ok(Err(err)) => return ProbeReport::unresolved(format!("域名解析失败：{err}")),
        Err(mpsc::RecvTimeoutError::Timeout) => {
            return ProbeReport::unresolved("解析超时".to_string())
        }
        Err(mpsc::RecvTimeoutError::Disconnected) => {
            return ProbeReport::unresolved("解析线程异常退出".to_string())
        }
    };
    if addrs.is_empty() {
        return ProbeReport::unresolved("域名没有解析出任何地址".to_string());
    }

    let total = addrs.len();
    let mut last_err = String::new();
    for (index, addr) in addrs.into_iter().enumerate() {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        // 每个地址只拿「剩余预算 / 待试地址数」：第一个地址黑洞化（比如 v6 地址
        // 被防火墙静默丢弃）时不能吃满整个预算，后面的地址才有机会试。
        let pending = (total - index) as u32;
        let share = (remaining / pending).max(Duration::from_millis(250));
        match TcpStream::connect_timeout(&addr, share) {
            Ok(_) => return ProbeReport::reachable(),
            Err(err) => last_err = format!("{addr}: {err}"),
        }
    }

    if last_err.is_empty() {
        // 一个地址都没试上：预算全被解析吃掉，结论是「不知道」而不是「不通」。
        return ProbeReport::unresolved("解析耗尽了探活预算".to_string());
    }
    ProbeReport::unreachable(last_err)
}

/// 判定要不要拨号，并给一句用于日志的说明。
///
/// `probe` 为 `None` 只会在 `changed == true` 时出现（网络已经变了，不必再探）。
/// `changed == false` 配上 `None` 是防御分支：命令层读不到服务端地址时已经直接
/// 报错，保留这条是为了将来别处调用时不误重拨。
pub fn decide(changed: bool, probe: Option<ProbeOutcome>) -> (bool, &'static str) {
    if changed {
        return (true, "网络出口已变化");
    }
    match probe {
        Some(ProbeOutcome::Unreachable) => (true, "隧道探活失败"),
        Some(ProbeOutcome::Unresolved) => (false, "探活结果未知（地址或解析异常），不重拨"),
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

    /// 防御分支：没变化又没探活结果时不能重拨（命令层不会走到，但别处可能调）。
    #[test]
    fn decide_false_without_probe_is_not_a_redial() {
        assert_eq!(decide(false, None).0, false, "没有探活结果不等于隧道挂了");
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

    /// 服务器地址拆分真值表：无端口补 443，裸 IPv6 不按冒号误切。
    #[test]
    fn split_host_port_handles_all_forms() {
        assert_eq!(split_host_port("[::1]:9").unwrap(), ("::1".to_string(), 9));
        assert_eq!(
            split_host_port("vpn.example.com:1218").unwrap(),
            ("vpn.example.com".to_string(), 1218)
        );
        assert_eq!(
            split_host_port("vpn.example.com").unwrap(),
            ("vpn.example.com".to_string(), 443)
        );
        assert!(split_host_port("127.0.0.1:99999").is_err(), "端口越界应报错");
        assert!(split_host_port("").is_err(), "空串应报错");
        assert!(split_host_port("   ").is_err(), "只有空白应报错");
        assert_eq!(
            split_host_port("::1").unwrap(),
            ("::1".to_string(), 443),
            "裸 IPv6 整串当 host"
        );
    }

    /// 探活：本地起一个监听就算通；关掉之后同一个端口必然连不上。
    #[test]
    fn probe_reports_reachable_and_unreachable() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        assert_eq!(
            probe_server(&addr, Duration::from_millis(500)).outcome,
            ProbeOutcome::Reachable
        );
        drop(listener);
        let report = probe_server(&addr, Duration::from_millis(500));
        assert_eq!(report.outcome, ProbeOutcome::Unreachable);
        assert!(!report.detail.is_empty(), "连不上要带原因");
    }

    /// 地址不合法 / 解析不出来时不能报「不通」，否则 DNS 抖动会触发无谓重拨。
    /// 用非法端口造失败：不碰真实解析，结果稳定。
    #[test]
    fn probe_reports_unresolved_for_bad_host() {
        let report = probe_server("127.0.0.1:99999", Duration::from_millis(300));
        assert_eq!(report.outcome, ProbeOutcome::Unresolved);
        assert!(!report.detail.is_empty(), "解析失败要带原因");
    }

    /// 解析出多个地址时要逐个尝试：localhost 在 v6-first 的机器上第一个地址可能连不上。
    #[test]
    fn probe_tries_every_resolved_address() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let report = probe_server(&format!("localhost:{port}"), Duration::from_millis(500));
        assert_eq!(
            report.outcome,
            ProbeOutcome::Reachable,
            "detail: {}",
            report.detail
        );
    }
}
