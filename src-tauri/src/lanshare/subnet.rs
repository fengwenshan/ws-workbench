//! 子网扫描兜底发现：组播在虚拟网卡 / VPN 环境下失效时的第二条路。
//!
//! 为什么需要：UDP 组播在 Parallels / VMware 虚拟网卡、utun 隧道并存的机器上
//! 会整段失效——`IP_ADD_MEMBERSHIP` 成员关系绑错接口、`IP_MULTICAST_IF` 出口
//! 报 `No route to host`，表现是「连续几小时收到 0 个 announce、连自己的回环
//! 都收不到」。LocalSend 在同样的机器上能发现，靠的就是组播之外还会扫本地
//! 网段直连 HTTP `/info`。我们照搬这条兜底路：TCP 可达就能被发现，与组播无关。
//!
//! 触发由发现线程按 `SCAN_INTERVAL` 驱动（见 `discovery::run`）；扫描本身放在
//! 独立线程里并发跑，单 IP 超时短，不阻塞组播的 recv 循环。
//!
//! TODO(platform-verify:windows): Hyper-V / WSL 虚拟交换机 + VPN 并存时子网扫描能否发现设备；
//! 验证步骤：在开着 Hyper-V 默认交换机与 WSL 的 Windows 机装本版，两台机器同网段互开 LANLink，
//! 手动确认左栏互相出现且在线点常亮；期望：即使组播日志「收到 0」，扫描也能在 10 秒内发现对方。

use std::collections::HashSet;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use super::protocol::InfoResponse;
use super::{lock_inner, unix_millis, DiscoveryNetwork, InnerRef};

/// 多久扫一轮。组播正常时这是多余的保险，放慢一点省流量；
/// 组播失效时设备上一次 announce 已经进不来，靠这轮续命。必须小于 PEER_TIMEOUT，
/// 否则扫到的设备在两轮之间会被 `prune_peers` 清掉，面板上闪一下就没。
const SCAN_INTERVAL: Duration = Duration::from_secs(10);

/// 单 IP 的 TCP 连接 / 读写超时。局域网内正常设备毫秒级响应，
/// 200ms 足够；再长扫一个 /24 就要几十秒了。
const PROBE_TIMEOUT: Duration = Duration::from_millis(200);

/// 每个扫描线程负责的 IP 数，以及线程数上限。
///
/// 单 IP 最坏耗时约 400ms（连不上 200ms + 连上了不吭声再等 200ms 读超时），
/// 所以一轮扫描的墙钟时间 ≈ 每线程 IP 数 × 400ms，与地址段个数无关。
/// 取 16：现场那种 4 个网段（约 1000 个 IP）会开满 64 个线程，
/// 一轮压在 6.5 秒内，稳稳落在 10 秒扫描间隔与 15 秒离线阈值之间；
/// 只有一两个网段时线程更少，不会为 500 个地址就开几十个线程。
const IPS_PER_THREAD: usize = 16;
const MAX_SCAN_THREADS: usize = 64;
/// 网段前缀小于 `/22` 时只扫描该地址所在的 `/22`。
///
/// 现场 VPN 地址池就是 `/22`（`192.168.136.0/22`），对端在同一个 `/22`
/// 的 `192.168.139.0/24`；按 `/24` 扫会漏掉。继续放大到 `/16` 会一次展开
/// 六万多个地址，超出扫描间隔，所以最宽只到 `/22`（约 1024 个目标）。
const MIN_SCAN_PREFIX: u8 = 22;

/// 子网扫描线程句柄：Drop 时置停止标记并 join。
pub(crate) struct SubnetScanner {
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl SubnetScanner {
    /// 启动扫描线程。`inner` / `http_port` 与发现线程共用；`changed` 在发现新设备时
    /// 被置位，发现线程据此推快照刷新面板。
    pub(crate) fn start(
        inner: InnerRef,
        http_port: u16,
        stop: Arc<AtomicBool>,
        changed: Arc<AtomicBool>,
    ) -> Self {
        let thread_stop = stop.clone();
        let handle = std::thread::spawn(move || {
            run(inner, http_port, thread_stop, changed);
        });
        Self {
            stop,
            handle: Some(handle),
        }
    }
}

impl Drop for SubnetScanner {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn run(inner: InnerRef, http_port: u16, stop: Arc<AtomicBool>, changed: Arc<AtomicBool>) {
    let mut last_scan: Option<Instant> = None;
    let mut last_ranges: Vec<String> = Vec::new();
    while !stop.load(Ordering::Relaxed) {
        let due = last_scan
            .map(|at| at.elapsed() >= SCAN_INTERVAL)
            .unwrap_or(true);
        if due {
            last_scan = Some(Instant::now());
            // 与发现线程同一套规则：指定了网卡就只扫该地址所在网段，否则扫全部
            // 候选地址所在网段。前缀从网卡拿（VPN 可能是 /22），不能固定按 /24。
            let networks = super::local_discovery_networks();
            let candidates: Vec<String> =
                networks.iter().map(|network| network.ip.clone()).collect();
            let selected = lock_inner(&inner).settings.discovery_ip.clone();
            let addresses = super::effective_discovery_addresses(selected.as_deref(), &candidates);
            let active_networks = networks_for_addresses(&networks, &addresses);
            let targets = scan_targets(&active_networks);
            let ranges = scan_ranges(&active_networks);
            if ranges != last_ranges {
                super::logs::info(format!(
                    "子网扫描范围：{}（{} 个地址）",
                    if ranges.is_empty() {
                        "（无）".to_string()
                    } else {
                        ranges.join("、")
                    },
                    targets.len()
                ));
                last_ranges = ranges;
            }
            let found = probe_concurrently(&targets, http_port, &stop);
            // 注入 peer 表放回单线程做，避免扫描线程之间抢业务锁
            let mut injected = 0usize;
            for (ip, info) in found {
                if inject_peer(&inner, ip, &info) {
                    injected += 1;
                }
            }
            if injected > 0 {
                changed.store(true, Ordering::SeqCst);
                super::logs::info(format!("子网扫描发现 {injected} 台设备"));
            }
        }
        // 停止时最多等 200ms，和 PROBE_TIMEOUT 一个量级
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// 按生效地址筛选出要扫描的网段，保留地址与前缀的对应关系。
fn networks_for_addresses(
    networks: &[DiscoveryNetwork],
    addresses: &[String],
) -> Vec<DiscoveryNetwork> {
    networks
        .iter()
        .filter(|network| addresses.iter().any(|ip| ip == &network.ip))
        .cloned()
        .collect()
}

/// 实际扫描时使用的前缀：过宽的网段截到 `/22`，避免一次展开几万个地址。
fn scan_prefix(prefix: u8) -> u8 {
    prefix.clamp(MIN_SCAN_PREFIX, 32)
}

/// 把地址按前缀对齐到网段起始地址。
fn network_base(ip: Ipv4Addr, prefix: u8) -> Ipv4Addr {
    let mask = if prefix == 0 {
        0
    } else {
        u32::MAX << (32 - prefix)
    };
    Ipv4Addr::from(u32::from(ip) & mask)
}

/// 给日志用的、实际会扫描的网段列表（已按 `/22` 上限截断）。
fn scan_ranges(networks: &[DiscoveryNetwork]) -> Vec<String> {
    networks
        .iter()
        .filter_map(|network| {
            let ip = network.ip.parse::<Ipv4Addr>().ok()?;
            let prefix = scan_prefix(network.prefix);
            Some(format!("{}/{}", network_base(ip, prefix), prefix))
        })
        .collect()
}

/// 候选地址：给定本机 IPv4 所在网段的全部主机地址。
///
/// 按网卡真实前缀展开（VPN 常见 `/22`），前缀小于 `/22` 时只扫该地址所在的
/// 那块 `/22`，避免 `/16` 之类的宽网段把扫描量放大到几万。去掉网络地址、广播
/// 地址与本机地址；多个网段落在同一子网时目标去重。
fn scan_targets(networks: &[DiscoveryNetwork]) -> Vec<Ipv4Addr> {
    let mut targets: Vec<Ipv4Addr> = Vec::new();
    let mut seen = HashSet::new();
    for network in networks {
        let Ok(ip) = network.ip.parse::<Ipv4Addr>() else {
            continue;
        };
        let prefix = scan_prefix(network.prefix);
        let base = u32::from(network_base(ip, prefix));
        let host_count = 1u32 << (32 - prefix);
        // 网络地址与广播地址不扫；/31、/32 没有可扫主机。
        for offset in 1..host_count.saturating_sub(1) {
            let candidate = Ipv4Addr::from(base + offset);
            if candidate == ip || !seen.insert(candidate) {
                continue;
            }
            targets.push(candidate);
        }
    }
    targets.sort_unstable();
    targets
}

/// 用 scoped 线程并发探测一批 IP，返回所有成功的 `(ip, info)`。
/// scope 保证线程在函数返回前 join，不会留下悬空线程。
fn probe_concurrently(
    targets: &[Ipv4Addr],
    http_port: u16,
    stop: &Arc<AtomicBool>,
) -> Vec<(Ipv4Addr, InfoResponse)> {
    let found = std::sync::Mutex::new(Vec::new());
    // 每个线程分多少个地址：既不少于 IPS_PER_THREAD，也保证线程数不超过上限
    let per_thread = targets
        .len()
        .div_ceil(MAX_SCAN_THREADS)
        .max(IPS_PER_THREAD);
    std::thread::scope(|scope| {
        for batch in targets.chunks(per_thread) {
            if stop.load(Ordering::Relaxed) {
                break;
            }
            let found = &found;
            let stop = &stop;
            scope.spawn(move || {
                for ip in batch {
                    if stop.load(Ordering::Relaxed) {
                        break;
                    }
                    if let Some(info) = probe_info(*ip, http_port) {
                        found.lock().unwrap().push((*ip, info));
                    }
                }
            });
        }
    });
    found.into_inner().unwrap_or_default()
}

/// 对单个 IP 发 `GET /info`，解析出对端身份。任何一步失败都返回 None，
/// 扫描是尽力而为，不能因为个别地址超时就中断整轮。
fn probe_info(ip: Ipv4Addr, http_port: u16) -> Option<InfoResponse> {
    let addr = SocketAddr::new(std::net::IpAddr::V4(ip), http_port);
    let mut stream = TcpStream::connect_timeout(&addr, PROBE_TIMEOUT).ok()?;
    stream.set_read_timeout(Some(PROBE_TIMEOUT)).ok()?;
    stream.set_write_timeout(Some(PROBE_TIMEOUT)).ok()?;
    let request = format!(
        "GET /api/lanshare/v1/info HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(request.as_bytes()).ok()?;
    stream.flush().ok()?;

    let mut reader = BufReader::new(stream);
    // 状态行
    let mut status = String::new();
    reader.read_line(&mut status).ok()?;
    if !status.contains(" 200 ") {
        return None;
    }
    // 跳过响应头，读空行结束
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).ok()? == 0 {
            return None;
        }
        if line == "\r\n" || line == "\n" {
            break;
        }
    }
    let mut body = String::new();
    reader.read_to_string(&mut body).ok()?;
    serde_json::from_str::<InfoResponse>(&body).ok()
}

/// 把扫描到的设备写进 peer 表。构造一个最小 announce：alias / fingerprint /
/// port 来自 `/info`，地址列表只放扫描命中的那个 IP（它此刻确实可达）。
fn inject_peer(inner: &InnerRef, ip: Ipv4Addr, info: &InfoResponse) -> bool {
    if info.version != super::PROTOCOL_VERSION || info.fingerprint.trim().is_empty() {
        return false;
    }
    let announce = super::protocol::Announce::new(
        info.alias.clone(),
        info.fingerprint.clone(),
        info.port,
    )
    .with_addresses(vec![ip.to_string()]);
    let addr = SocketAddr::new(std::net::IpAddr::V4(ip), info.port);
    let now = Instant::now();
    let now_ms = unix_millis();
    let mut guard = lock_inner(inner);
    let self_fingerprint = guard.settings.fingerprint.clone();
    if info.fingerprint == self_fingerprint {
        return false;
    }
    let update = guard.upsert_peer(&announce, addr, now, now_ms);
    update.changed || update.seen
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::net::TcpListener;

    fn network(ip: &str, prefix: u8) -> DiscoveryNetwork {
        DiscoveryNetwork {
            ip: ip.to_string(),
            prefix,
        }
    }

    /// 起一个应答 `/info` 的 mock 接收端，验证 probe_info 能解析真实 HTTP 响应
    fn mock_info_server() -> (u16, std::thread::JoinHandle<()>) {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buf = [0u8; 1024];
            let _ = stream.read(&mut buf);
            let body = r#"{"alias":"zlq-mac","fingerprint":"AA:BB:CC:DD:EE:FF","port":53417,"version":1}"#;
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            stream.write_all(head.as_bytes()).unwrap();
            stream.write_all(body.as_bytes()).unwrap();
            stream.flush().unwrap();
        });
        (port, handle)
    }

    #[test]
    fn probe_info_parses_peer_identity() {
        let (port, handle) = mock_info_server();
        let info = probe_info(Ipv4Addr::LOCALHOST, port).expect("应解析出 info");
        assert_eq!(info.alias, "zlq-mac");
        assert_eq!(info.fingerprint, "AA:BB:CC:DD:EE:FF");
        assert_eq!(info.port, 53417);
        assert_eq!(info.version, 1);
        handle.join().unwrap();
    }

    /// 完整链路：扫到 /info → 注入 peer 表 → 快照里能看到这台设备。
    /// 这是「组播全挂、只有 TCP 通」时唯一还有效的发现路径，必须整条走通。
    #[test]
    fn injected_scan_result_shows_up_as_peer() {
        let (port, handle) = mock_info_server();
        let info = probe_info(Ipv4Addr::LOCALHOST, port).expect("应解析出 info");
        handle.join().unwrap();

        let dir = tempfile::tempdir().unwrap();
        let state = super::super::LanShareState::new(dir.path().join("recv"));
        assert!(
            inject_peer(&state.inner, Ipv4Addr::LOCALHOST, &info),
            "首次扫到应算新增"
        );

        let inner = lock_inner(&state.inner);
        let peer = inner
            .peer_by_fingerprint("AA:BB:CC:DD:EE:FF")
            .expect("扫描到的设备应进 peer 表");
        assert_eq!(peer.alias, "zlq-mac");
        assert_eq!(peer.ip, "127.0.0.1", "地址必须是扫到的那个，不能用虚拟网卡地址");
        assert_eq!(peer.port, 53417);
    }

    /// 下一轮扫描命中同一台设备时，别名地址都没变，但也要算「有更新」，
    /// 否则 15 秒过期后设备会在面板上闪掉。
    #[test]
    fn repeat_scan_keeps_peer_alive_without_change() {
        let (port, handle) = mock_info_server();
        let info = probe_info(Ipv4Addr::LOCALHOST, port).expect("应解析出 info");
        handle.join().unwrap();

        let dir = tempfile::tempdir().unwrap();
        let state = super::super::LanShareState::new(dir.path().join("recv"));
        assert!(inject_peer(&state.inner, Ipv4Addr::LOCALHOST, &info));
        assert!(
            inject_peer(&state.inner, Ipv4Addr::LOCALHOST, &info),
            "重复扫到必须续期，否则两轮之间会掉线"
        );
        assert_eq!(lock_inner(&state.inner).peers.len(), 1);
    }

    /// 手工冒烟：在真实网络上跑一轮扫描，只打印结果不注入任何状态。
    /// `cargo test --lib -- --ignored real_lan_scan --nocapture`
    /// 可设置 `LANSHARE_SCAN_IP=192.168.136.98` 只扫指定本机地址所在网段。
    #[test]
    #[ignore = "需要真实局域网，手工冒烟用"]
    fn real_lan_scan() {
        let started = Instant::now();
        let networks = super::super::local_discovery_networks();
        let candidates: Vec<String> = networks.iter().map(|network| network.ip.clone()).collect();
        let selected = std::env::var("LANSHARE_SCAN_IP").ok();
        let addresses = super::super::effective_discovery_addresses(selected.as_deref(), &candidates);
        let active_networks = networks_for_addresses(&networks, &addresses);
        let targets = scan_targets(&active_networks);
        println!(
            "扫描网段 {}，目标 {} 个，用时 {:?}",
            scan_ranges(&active_networks).join("、"),
            targets.len(),
            started.elapsed()
        );
        let stop = Arc::new(AtomicBool::new(false));
        let found = probe_concurrently(&targets, super::super::DISCOVERY_PORT, &stop);
        println!("扫描耗时 {:?}", started.elapsed());
        for (ip, info) in &found {
            println!("  {ip} -> {} ({}:{})", info.alias, info.fingerprint, info.port);
        }
        println!("共发现 {} 台", found.len());
        assert!(started.elapsed() < SCAN_INTERVAL, "一轮扫描必须放进扫描间隔内");
    }

    #[test]
    fn scan_targets_cover_local_subnet_without_self() {
        // 用纯函数验证网段展开规则（真实网卡由 local_discovery_networks 提供，
        // 测试机地址不稳定，这里只测展开算法本身）。
        let targets = scan_targets(&[network("192.168.1.7", 24)]);
        assert_eq!(targets.len(), 253);
        assert!(!targets.contains(&Ipv4Addr::new(192, 168, 1, 7)));
        assert!(targets.contains(&Ipv4Addr::new(192, 168, 1, 1)));
        assert!(targets.contains(&Ipv4Addr::new(192, 168, 1, 254)));
        assert!(!targets.contains(&Ipv4Addr::new(192, 168, 1, 0)));
        assert!(!targets.contains(&Ipv4Addr::new(192, 168, 1, 255)));
    }

    /// VPN 地址池是 `/22`，对端在同一个 `/22` 的另一个 `/24` 里；
    /// 扫描必须按真实前缀展开，否则会漏掉 192.168.139.212。
    #[test]
    fn scan_targets_use_interface_prefix() {
        let targets = scan_targets(&[network("192.168.136.98", 22)]);
        assert_eq!(targets.len(), 1021);
        assert!(targets.contains(&Ipv4Addr::new(192, 168, 139, 212)));
        assert!(!targets.contains(&Ipv4Addr::new(192, 168, 136, 98)));
        assert!(!targets.contains(&Ipv4Addr::new(192, 168, 136, 0)));
        assert!(!targets.contains(&Ipv4Addr::new(192, 168, 139, 255)));
    }

    /// 网段比 `/22` 更宽时只扫该地址所在的 `/22`，避免展开几万个地址。
    #[test]
    fn scan_targets_cap_wide_networks() {
        let targets = scan_targets(&[network("10.1.2.3", 16)]);
        assert_eq!(targets.len(), 1021);
        assert!(targets.contains(&Ipv4Addr::new(10, 1, 0, 1)));
        assert!(targets.contains(&Ipv4Addr::new(10, 1, 3, 254)));
        assert!(!targets.contains(&Ipv4Addr::new(10, 1, 4, 1)));
        assert!(!targets.contains(&Ipv4Addr::new(10, 1, 2, 3)));
    }

    /// 指定网卡后只扫该地址所在网段，不会再带上其它网卡（例如 LAN 或 VPN）。
    #[test]
    fn scan_targets_follow_selected_network_only() {
        let networks = [
            network("192.168.3.2", 24),
            network("192.168.136.98", 22),
        ];
        let candidates: Vec<String> = networks.iter().map(|item| item.ip.clone()).collect();
        let addresses = super::super::effective_discovery_addresses(
            Some("192.168.3.2"),
            &candidates,
        );
        let selected = networks_for_addresses(&networks, &addresses);
        let targets = scan_targets(&selected);
        assert_eq!(targets.len(), 253);
        assert!(!targets.contains(&Ipv4Addr::new(192, 168, 3, 2)));
        assert!(targets
            .iter()
            .all(|ip| ip.octets()[..3] == [192, 168, 3]));
        assert!(!targets
            .iter()
            .any(|ip| ip.octets()[..3] == [192, 168, 136]));
    }

    #[test]
    fn scan_interval_shorter_than_peer_timeout() {
        // 扫描必须比 peer 过期快，否则扫到的设备在两轮之间会掉线
        assert!(SCAN_INTERVAL < super::super::PEER_TIMEOUT);
    }
}
