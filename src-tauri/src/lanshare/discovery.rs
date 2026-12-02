//! UDP 组播发现：周期性 announce、peer 表维护、异常掉线的过期清理。
//!
//! 两个方向都用同一个 socket：
//! - 每 3 秒向 `224.0.0.167:53317` 发一次 announce（TTL=1，只在本网段）；
//! - 收到别人的 announce 时更新 peer 表；新设备 / 信息变化时立即回一次，
//!   让双方都能在一两秒内看到对方（回包按 fingerprint 限速 1 秒）。
//!
//! 换网（换 Wi-Fi / 拔插网线）后本机 IPv4 集合会变：组播成员关系绑在旧网卡地址上，
//! 必须重新 join，否则只发不收、别人看得见我们而我看不见别人。
//!
//! 读超时 500ms + `AtomicBool` 停止标记，停止时最多等半秒就能退出。

use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use tauri::{AppHandle, Manager};

use super::protocol::Announce;
use super::{
    emit_snapshot, local_ipv4_addresses, lock_inner, unix_millis, InnerRef, ANNOUNCE_INTERVAL,
    DISCOVERY_PORT, MULTICAST_GROUP,
};

/// 身份没解析出来（指纹还是 UUID）时多久重试一次。
///
/// 启动早于网络就绪时读不到 MAC，而"网络就绪"不一定伴随本机地址集合变化
/// （例如开机时 en0 已存在但还没拿到 IP，之后也没有新增地址），只靠换网检测会漏。
const IDENTITY_RETRY_INTERVAL: Duration = Duration::from_secs(30);

/// 多久检查一次本机 IPv4 集合。与 announce 同节拍即可：
/// `getifaddrs` 是纯系统调用，3 秒一次的成本可以忽略。
const NET_CHECK_INTERVAL: Duration = Duration::from_secs(3);

/// 发现线程的句柄：Drop 时置停止标记并 join。
pub(crate) struct DiscoveryHandle {
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl DiscoveryHandle {
    /// 绑定组播 socket 并启动发现线程；`http_port` 写进 announce 给对端回连。
    pub(crate) fn start(
        inner: InnerRef,
        http_port: u16,
        app: Option<AppHandle>,
    ) -> Result<Self, String> {
        let socket = bind_socket()?;
        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = stop.clone();
        let handle = std::thread::spawn(move || {
            run(inner, socket, http_port, thread_stop, app);
        });
        Ok(Self {
            stop,
            handle: Some(handle),
        })
    }
}

impl Drop for DiscoveryHandle {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

/// 绑定组播 socket 并加入本机所有 IPv4 网卡的组播组。
///
/// 用 socket2 显式开 `SO_REUSEADDR`：同机同时跑开发版 + 安装版（或测试脚本）时，
/// 两个 socket 都能绑 53317 并各自收到组播；std 的 `UdpSocket::bind` 没有这个选项。
fn bind_socket() -> Result<UdpSocket, String> {
    use socket2::{Domain, Protocol, Socket, Type};

    let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))
        .map_err(|err| format!("创建局域网发现 socket 失败：{err}"))?;
    socket
        .set_reuse_address(true)
        .map_err(|err| format!("设置局域网发现端口复用失败：{err}"))?;
    // macOS / BSD 上 UDP 端口复用还要 SO_REUSEPORT（Node 的 dgram reuseAddr 也是两个都设）；
    // Windows 没有这个选项，失败忽略即可。
    #[cfg(unix)]
    let _ = socket.set_reuse_port(true);
    socket
        .bind(&SocketAddr::from((Ipv4Addr::UNSPECIFIED, DISCOVERY_PORT)).into())
        .map_err(|err| format!("局域网发现端口 {DISCOVERY_PORT} 绑定失败：{err}"))?;
    let socket: UdpSocket = socket.into();

    socket
        .set_read_timeout(Some(Duration::from_millis(500)))
        .map_err(|err| format!("设置发现端口读超时失败：{err}"))?;
    // 同机调试（开发版 + 安装版）能收到自己发的 announce；业务侧按 fingerprint 忽略自己
    let _ = socket.set_multicast_loop_v4(true);
    let _ = socket.set_multicast_ttl_v4(1);

    join_multicast_on(&socket, &local_ipv4_addresses());
    Ok(socket)
}

/// 在这些地址对应的网卡上加入发现组播组。
///
/// 启动时调一次，**网络变化后还要再调**：组播成员关系是绑在网卡地址上的，
/// 换了 Wi-Fi / 拔插网线之后旧成员关系不再收包，不重新 join 就会出现
/// 「别人看得见我、我看不见别人」（`git` 上现场排查过的真实症状）。
fn join_multicast_on(socket: &UdpSocket, addresses: &[String]) {
    let group = Ipv4Addr::from(MULTICAST_GROUP);
    let mut joined = false;
    for address in addresses {
        if let Ok(ip) = address.parse::<Ipv4Addr>() {
            if socket.join_multicast_v4(&group, &ip).is_ok() {
                joined = true;
            }
        }
    }
    if !joined {
        // 拿不到网卡列表时退回默认接口再试一次；失败也不直接报错，
        // 单机（无网卡）场景下仍允许启动，只是发现不到别人。
        let _ = socket.join_multicast_v4(&group, &Ipv4Addr::UNSPECIFIED);
    }
}

/// 本机 IPv4 集合是否发生了变化（顺序无关）。
///
/// 发现线程用它在换网后决定要不要重新 join 组播、重建发送 socket。
fn address_set_changed(old: &[String], new: &[String]) -> bool {
    if old.len() != new.len() {
        return true;
    }
    let mut old_sorted: Vec<&String> = old.iter().collect();
    let mut new_sorted: Vec<&String> = new.iter().collect();
    old_sorted.sort();
    new_sorted.sort();
    old_sorted != new_sorted
}

fn run(
    inner: InnerRef,
    socket: UdpSocket,
    http_port: u16,
    stop: Arc<AtomicBool>,
    app: Option<AppHandle>,
) {
    let group_addr = SocketAddr::from((MULTICAST_GROUP, DISCOVERY_PORT));
    let mut buf = [0u8; 2048];
    let mut last_announce: Option<Instant> = None;
    let mut last_emit = Instant::now() - Duration::from_secs(1);
    let mut dirty = false;
    // 回包限速：fingerprint → 上次回 announce 的时间
    let mut last_reply: HashMap<String, Instant> = HashMap::new();
    // 发送 announce 用的 socket 按网卡各建一个：默认路由可能被 VPN（utun）占着，
    // 只靠一个 socket 发可能根本出不了物理网卡。按本机 IPv4 各绑一个发送源，
    // 保证每个物理 / 隧道网卡上都能发出组播（接收仍走上面绑定 53317 的 socket）。
    let mut senders = announce_senders();
    let mut addresses = local_ipv4_addresses();
    let mut senders_at = Instant::now();
    let mut addresses_at = Instant::now();
    // 身份兜底的下一次尝试时间（见 IDENTITY_RETRY_INTERVAL）
    let mut identity_retry_at = Instant::now() + IDENTITY_RETRY_INTERVAL;
    // 单播回包 / 心跳用的 socket：不绑网卡，让系统按目的地址选出口
    // （组播在 VPN、防火墙场景下经常只有一个方向通，单播能补上另一个方向）
    let unicast = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok();

    while !stop.load(Ordering::Relaxed) {
        // 换网检测：本机 IPv4 集合变了就重建发送网卡并**重新 join 组播**。
        // 只重建发送端是不够的——接收 socket 的成员关系还绑在旧地址上，
        // 现场表现就是「别人看得见我、我看不见别人」。
        if addresses_at.elapsed() >= NET_CHECK_INTERVAL {
            addresses_at = Instant::now();
            let current = local_ipv4_addresses();
            if address_set_changed(&addresses, &current) {
                join_multicast_on(&socket, &current);
                senders = announce_senders();
                addresses = current;
                senders_at = Instant::now();
                // 地址集合变了通常意味着「网络刚就绪」或「换了网络」：这时设备身份也该重算。
                // 启动早于 Wi-Fi 拿到 IP 时 `primary_mac()` 会取不到 MAC，旧指纹（含历史占位值）
                // 就会一直用下去，所以在发现线程里补这一次。
                if let Some(app) = app.as_ref() {
                    if app.state::<super::LanShareState>().refresh_identity(app) {
                        dirty = true;
                    }
                }
            }
        }
        // 身份兜底：指纹还不是 MAC（UUID 回退态）就定期重试，直到读到物理网卡为止。
        // 只在退化状态才跑，正常机器上不会走到这里。
        if Instant::now() >= identity_retry_at {
            identity_retry_at = Instant::now() + IDENTITY_RETRY_INTERVAL;
            let unresolved = {
                let guard = lock_inner(&inner);
                super::identity::normalize_mac(&guard.settings.fingerprint).is_none()
            };
            if unresolved {
                if let Some(app) = app.as_ref() {
                    if app.state::<super::LanShareState>().refresh_identity(app) {
                        dirty = true;
                    }
                }
            }
        }
        // 兜底：即使地址没变也定期重建发送 socket（网卡抖动、VPN 抢组播路由）
        if senders_at.elapsed() >= Duration::from_secs(60) {
            senders = announce_senders();
            addresses = local_ipv4_addresses();
            senders_at = Instant::now();
        }
        let due = last_announce
            .map(|at| at.elapsed() >= ANNOUNCE_INTERVAL)
            .unwrap_or(true);
        if due {
            send_announce(&inner, &senders, &addresses, http_port, group_addr);
            last_announce = Some(Instant::now());
            // 对已知设备再单播一遍：组播只有一个方向通时，对面也能靠这些包续上 last_seen
            if let Some(socket) = unicast.as_ref() {
                for addr in known_peer_addrs(&inner) {
                    send_announce_to(&inner, socket, addr, http_port, &addresses);
                }
            }
        }

        match socket.recv_from(&mut buf) {
            Ok((read, source)) => {
                let announce = match Announce::from_json(&buf[..read]) {
                    Ok(announce) if announce.is_valid() => announce,
                    _ => continue,
                };
                let self_fingerprint = lock_inner(&inner).settings.fingerprint.clone();
                if announce.fingerprint == self_fingerprint {
                    continue;
                }
                let now = Instant::now();
                let peer_addr = SocketAddr::new(source.ip(), announce.port);
                let update = {
                    let mut guard = lock_inner(&inner);
                    guard.upsert_peer(&announce, peer_addr, now, unix_millis())
                };
                // 心跳续期也算「列表有变化」：快照里的 last_seen_ms 必须跟着走，
                // 否则前端 10 秒后会把明明在线的设备画成灰点。
                // 但地址探测 / 立即回包只在展示信息变化时做（重操作，有 1 秒限速）。
                dirty |= update.changed || update.seen;

                // 新设备或信息变化时立刻回一次，加速互相发现；同一设备 1 秒内只回一次
                let may_reply = last_reply
                    .get(&announce.fingerprint)
                    .map(|at| at.elapsed() >= Duration::from_secs(1))
                    .unwrap_or(true);
                if update.changed {
                    super::logs::info(format!(
                        "发现设备 {}（{}）",
                        announce.alias, announce.addresses.join(", ")
                    ));
                    // 挨个探测它的地址，把连得上的那个写进 peer 表（开 VPN 时来源地址常常连不上）
                    let resolved =
                        resolve_peer_address(&inner, app.as_ref(), &announce.fingerprint);
                    if may_reply {
                        // 除了组播回包，再用单播直接回给探测成功的那个地址：
                        // 组播被单向拦住时，对面只有靠这一包才能看见我们
                        if let (Some(socket), Some(addr)) = (unicast.as_ref(), resolved) {
                            send_announce_to(&inner, socket, addr, http_port, &addresses);
                        }
                        send_announce(&inner, &senders, &addresses, http_port, group_addr);
                        last_reply.insert(announce.fingerprint.clone(), now);
                    }
                }
            }
            Err(err)
                if matches!(
                    err.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) => {}
            Err(_) => std::thread::sleep(Duration::from_millis(50)),
        }

        // peer 过期清理放在每轮循环，成本很低（peer 数量是局域网设备数）
        let pruned = {
            let mut guard = lock_inner(&inner);
            guard.prune_peers(Instant::now())
        };
        dirty |= pruned;

        // 快照事件限速 ≤1 次/秒，避免 announce 风暴把事件通道刷爆
        if dirty && last_emit.elapsed() >= Duration::from_secs(1) {
            emit_snapshot(&inner, app.as_ref());
            dirty = false;
            last_emit = Instant::now();
        }
    }

    // 退出前再推一次，面板能立刻看到「设备已清空」
    emit_snapshot(&inner, app.as_ref());
}

/// 为每块本机网卡建一个 announce 发送 socket。
///
/// 绑到网卡自己的 IPv4 上，并且显式设 `IP_MULTICAST_IF`：只绑源地址不够——
/// Windows 发组播是按路由表选出口的，开着 VPN 时 `224.0.0.0/4` 会走虚拟网卡，
/// announce 根本出不了物理网卡（对端也就永远看不到我们）。
fn announce_senders() -> Vec<UdpSocket> {
    use socket2::{Domain, Protocol, Socket, Type};

    let mut sockets = Vec::new();
    for address in local_ipv4_addresses() {
        let Ok(ip) = address.parse::<Ipv4Addr>() else {
            continue;
        };
        let Ok(socket) = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP)) else {
            continue;
        };
        if socket.bind(&SocketAddr::from((ip, 0)).into()).is_err() {
            continue;
        }
        // 出口网卡固定到这块网卡，绕开 VPN 抢走组播路由的问题
        let _ = socket.set_multicast_if_v4(&ip);
        let _ = socket.set_multicast_loop_v4(true);
        let _ = socket.set_multicast_ttl_v4(1);
        sockets.push(socket.into());
    }
    if sockets.is_empty() {
        // 枚举不到网卡时退回默认出口，至少保证单机 / 特殊网卡环境下还能发
        if let Ok(socket) = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)) {
            let _ = socket.set_multicast_loop_v4(true);
            let _ = socket.set_multicast_ttl_v4(1);
            sockets.push(socket);
        }
    }
    sockets
}

/// 探测一台设备的所有候选地址，把能连上的写回 peer 表（面板上显示的就是它），并返回该地址。
///
/// 放在发现线程里同步做：只在设备新出现 / 地址表变化时触发，最多阻塞一两秒。
fn resolve_peer_address(
    inner: &InnerRef,
    app: Option<&AppHandle>,
    fingerprint: &str,
) -> Option<SocketAddr> {
    let peer = lock_inner(inner).peer_by_fingerprint(fingerprint)?;
    let send_peer = super::client::SendPeer {
        fingerprint: peer.fingerprint.clone(),
        alias: peer.alias.clone(),
        ip: peer.ip.clone(),
        port: peer.port,
        addresses: peer.addresses.clone(),
    };
    let resolved = super::client::resolve_peer(&send_peer, inner, app).ok()?;
    format!("{}:{}", resolved.ip, resolved.port)
        .parse::<SocketAddr>()
        .ok()
}

/// 已知设备当前选定的地址（单播心跳用）
fn known_peer_addrs(inner: &InnerRef) -> Vec<SocketAddr> {
    let guard = lock_inner(inner);
    let mut addrs: Vec<SocketAddr> = guard
        .peers
        .values()
        .filter_map(|entry| {
            format!("{}:{}", entry.peer.ip, entry.peer.port)
                .parse()
                .ok()
        })
        .collect();
    addrs.sort();
    addrs.dedup();
    addrs
}

fn announce_payload(inner: &InnerRef, http_port: u16, addresses: &[String]) -> String {
    let guard = lock_inner(inner);
    Announce::new(
        guard.effective_alias(),
        guard.settings.fingerprint.clone(),
        http_port,
    )
    .with_addresses(addresses.to_vec())
    .to_json()
}

fn send_announce(
    inner: &InnerRef,
    senders: &[UdpSocket],
    addresses: &[String],
    http_port: u16,
    group: SocketAddr,
) {
    let payload = announce_payload(inner, http_port, addresses);
    for socket in senders {
        // 单块网卡发送失败（网卡刚断开等）不影响其它网卡
        let _ = socket.send_to(payload.as_bytes(), group);
    }
}

/// 单播一份 announce 给某个已知地址（补组播只有一个方向通的情况）
fn send_announce_to(
    inner: &InnerRef,
    socket: &UdpSocket,
    addr: SocketAddr,
    http_port: u16,
    addresses: &[String],
) {
    let payload = announce_payload(inner, http_port, addresses);
    let _ = socket.send_to(payload.as_bytes(), addr);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn addrs(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    /// 顺序不同不算换网：枚举网卡顺序本来就可能变。
    #[test]
    fn address_set_ignores_order() {
        assert!(!address_set_changed(
            &addrs(&["10.0.0.2", "192.168.1.5"]),
            &addrs(&["192.168.1.5", "10.0.0.2"]),
        ));
    }

    /// 换 Wi-Fi：地址变了，必须重新 join，否则只发不收。
    #[test]
    fn address_set_detects_network_switch() {
        assert!(address_set_changed(
            &addrs(&["192.168.1.120"]),
            &addrs(&["10.51.32.231"]),
        ));
    }

    /// 插上 VPN / 拔网线：集合数量变化也算换网。
    #[test]
    fn address_set_detects_added_and_removed() {
        assert!(address_set_changed(&addrs(&["192.168.1.120"]), &addrs(&["192.168.1.120", "10.8.0.2"])));
        assert!(address_set_changed(&addrs(&["192.168.1.120", "10.8.0.2"]), &addrs(&["192.168.1.120"])));
        assert!(address_set_changed(&[], &addrs(&["192.168.1.120"])));
        assert!(!address_set_changed(&[], &[]));
    }

    #[test]
    fn multicast_group_is_lan_only() {
        // 224.0.0.0/4 第一个字节的高 4 位是 1110；TTL=1 由 socket 选项保证
        assert_eq!(MULTICAST_GROUP[0] & 0xF0, 0xE0);
        assert_eq!(DISCOVERY_PORT, 53317);
        assert_eq!(super::super::PROTOCOL_VERSION, 1);
    }

    #[test]
    fn announce_produced_by_runtime_is_valid() {
        let dir = tempfile::tempdir().unwrap();
        let state = super::super::LanShareState::new(dir.path().join("recv"));
        let announce = {
            let guard = lock_inner(&state.inner);
            Announce::new(
                guard.effective_alias(),
                guard.settings.fingerprint.clone(),
                53317,
            )
        };
        assert!(announce.is_valid());
        assert_eq!(announce.port, 53317);
        assert!(!announce.alias.trim().is_empty());
        assert!(!announce.fingerprint.trim().is_empty());
    }
}
