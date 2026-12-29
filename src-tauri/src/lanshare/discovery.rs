//! UDP 组播发现：周期性 announce、peer 表维护、异常掉线的过期清理。
//!
//! 两个方向都用同一个 socket：
//! - 每 3 秒向 `224.0.0.167:53417` 发一次 announce（TTL=1，只在本网段）；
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
    discovery_addresses_from, effective_discovery_addresses, emit_snapshot, local_ipv4_addresses,
    lock_inner, selected_discovery_address, unix_millis, InnerRef, ANNOUNCE_INTERVAL,
    DISCOVERY_PORT, MULTICAST_GROUP,
};

/// 发现线程自检日志的节拍：每分钟一行「发多少 / 收多少 / 有没有失败」，
/// 现场不抓包也能判断是「没发出去」「发出去没人回」还是「线程死了」（日志彻底停了）。
const STATS_INTERVAL: Duration = Duration::from_secs(60);

/// 身份没解析出来（指纹还是 UUID）时多久重试一次。
///
/// 启动早于网络就绪时读不到 MAC，而"网络就绪"不一定伴随本机地址集合变化
/// （例如开机时 en0 已存在但还没拿到 IP，之后也没有新增地址），只靠换网检测会漏。
const IDENTITY_RETRY_INTERVAL: Duration = Duration::from_secs(30);

/// 多久检查一次本机 IPv4 集合。与 announce 同节拍即可：
/// `getifaddrs` 是纯系统调用，3 秒一次的成本可以忽略。
const NET_CHECK_INTERVAL: Duration = Duration::from_secs(3);

/// 发现线程自检统计：每分钟汇总一次，也在发送 / 加入组播失败时按需落日志。
#[derive(Default)]
struct DiscoveryStats {
    sent: u64,
    send_failed: u64,
    unicast_sent: u64,
    recv: u64,
    invalid: u64,
    self_skipped: u64,
    last_source: Option<String>,
    /// 已经记过日志的发送错误（同样的错误不重复刷）
    logged_errors: std::collections::HashSet<String>,
}

impl DiscoveryStats {
    /// 汇总后把窗口计数清零（`logged_errors` 与最近来源保留）。
    fn reset_window(&mut self) {
        self.sent = 0;
        self.send_failed = 0;
        self.unicast_sent = 0;
        self.recv = 0;
        self.invalid = 0;
        self.self_skipped = 0;
        self.last_source = None;
    }

    /// 同一个发送错误只记一次，避免每 3 秒刷一行。
    fn note_send_error(&mut self, phase: &str, err: &str) {
        let key = format!("{phase}:{err}");
        if self.logged_errors.insert(key) {
            super::logs::warn(format!("发送 announce 失败（{phase}）：{err}"));
        }
    }

    fn note_sender_problems(&mut self, problems: &[String]) {
        if problems.is_empty() {
            return;
        }
        let key = problems.join("；");
        if self.logged_errors.insert(format!("senders:{key}")) {
            super::logs::warn(format!("发送 socket 异常：{key}"));
        }
    }
}

/// 解析失败 / 校验失败的 announce 也值得记一笔：版本不一致、app tag 不对都会走到这里，
/// 现场表现就是「两台都在线但互相看不见」。
fn invalid_reason(raw: &[u8]) -> String {
    match Announce::from_json(raw) {
        Ok(announce) => {
            if announce.app != super::APP_TAG {
                format!("app 标识不符（{}）", announce.app)
            } else if announce.version != super::PROTOCOL_VERSION {
                format!("协议版本不符（收到 {}，期望 {}）", announce.version, super::PROTOCOL_VERSION)
            } else if announce.fingerprint.trim().is_empty() {
                "fingerprint 为空".to_string()
            } else if announce.port == 0 {
                "端口为 0".to_string()
            } else {
                "格式不符".to_string()
            }
        }
        Err(err) => format!("解析失败（{err}）"),
    }
}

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

/// 绑定组播 socket。**不在这里加入组播组**：成员关系由发现线程按当前生效地址
/// 维护（`sync_multicast_membership`），设置里切换网卡时才能把旧地址 leave 掉。
///
/// 用 socket2 显式开 `SO_REUSEADDR`：同机同时跑开发版 + 安装版（或测试脚本）时，
/// 两个 socket 都能绑 53417 并各自收到组播；std 的 `UdpSocket::bind` 没有这个选项。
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
    Ok(socket)
}

/// 按目标地址同步组播成员关系：新地址 join、不再使用的地址 leave。
///
/// 组播成员关系是绑在网卡地址上的：换了 Wi-Fi / 拔插网线之后旧成员关系不再收包，
/// 必须重新 join；用户在设置里切换发现网卡时，还要把被排除网卡的旧成员关系 leave 掉，
/// 否则接收 socket 仍会收到那些网卡的组播，与「只用这块网卡」的语义不符。
///
/// `joined` 记录当前已加入的地址（含默认接口回退 `0.0.0.0`）。`allow_default` 为
/// false（用户明确选了网卡）时，加入失败不回退默认接口，避免继续收到被排除网卡的广播。
fn sync_multicast_membership(
    socket: &UdpSocket,
    joined: &mut Vec<Ipv4Addr>,
    addresses: &[String],
    allow_default: bool,
) -> Vec<String> {
    let group = Ipv4Addr::from(MULTICAST_GROUP);
    let mut target: Vec<Ipv4Addr> = addresses
        .iter()
        .filter_map(|address| address.parse::<Ipv4Addr>().ok())
        .collect();
    target.sort();
    target.dedup();
    let mut problems: Vec<String> = Vec::new();
    joined.retain(|ip| {
        if target.contains(ip) {
            true
        } else {
            // 网卡已断开时 leave 也会失败，忽略即可（该地址对应的成员关系随网卡消失）
            let _ = socket.leave_multicast_v4(&group, ip);
            false
        }
    });
    for ip in &target {
        if joined.contains(ip) {
            continue;
        }
        match socket.join_multicast_v4(&group, ip) {
            Ok(()) => joined.push(*ip),
            // 成员关系已在这块网卡上（换网抖动 / 重复 join）就是成功，不能当失败刷日志；
            // EADDRINUSE 在 BSD 系就是「已加入」的意思。
            Err(err) if err.kind() == std::io::ErrorKind::AddrInUse => joined.push(*ip),
            Err(err) => problems.push(format!("{ip}：{err}")),
        }
    }
    if joined.is_empty() && allow_default {
        // 拿不到网卡列表时退回默认接口再试一次；失败也不直接报错，
        // 单机（无网卡）场景下仍允许启动，只是发现不到别人。
        match socket.join_multicast_v4(&group, &Ipv4Addr::UNSPECIFIED) {
            Ok(()) => {
                joined.push(Ipv4Addr::UNSPECIFIED);
                problems.push("已回退到默认接口加入组播".to_string());
            }
            Err(err) if err.kind() == std::io::ErrorKind::AddrInUse => {
                joined.push(Ipv4Addr::UNSPECIFIED);
            }
            Err(err) => problems.push(format!("默认接口加入组播也失败：{err}")),
        }
    }
    problems
}

/// 加入组播的结果落日志：成功时一行带地址，失败时逐条列出原因（现场最需要的就是这个）。
fn log_join_report(addresses: &[String], joined: usize, problems: &[String]) {
    if problems.is_empty() {
        super::logs::info(format!(
            "加入组播组 224.0.0.167：{joined} 块网卡成功（{}）",
            if addresses.is_empty() {
                "无本机地址".to_string()
            } else {
                addresses.join("、")
            }
        ));
    } else {
        super::logs::warn(format!(
            "加入组播组 224.0.0.167：成功 {joined} 块；异常 {}",
            problems.join("；")
        ));
    }
}

/// 日志里的发现地址来源说明：指定了哪块网卡，或自动使用全部网卡。
fn discovery_selection_text(selected: Option<&str>, restricted: bool) -> String {
    if restricted {
        format!("指定 {}", selected.unwrap_or(""))
    } else {
        "自动：全部网卡".to_string()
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
    let mut stats = DiscoveryStats::default();
    let mut stats_at = Instant::now();
    // 发现使用的地址：设置里可能指定了某块网卡，也可能使用全部候选（自动）。
    // 接收 socket 的组播成员关系与发送 socket 都按生效地址同步；指定网卡时不保留
    // 默认路由兜底，否则广播又可能从 VPN / 别的网卡发出去。
    let mut raw_addresses = local_ipv4_addresses();
    let candidates = discovery_addresses_from(&raw_addresses);
    let mut selected = lock_inner(&inner).settings.discovery_ip.clone();
    let mut addresses = effective_discovery_addresses(selected.as_deref(), &candidates);
    let mut restricted = selected_discovery_address(selected.as_deref(), &candidates).is_some();
    if selected.as_deref().map(|ip| !ip.trim().is_empty()).unwrap_or(false) && !restricted {
        super::logs::warn(format!(
            "选定的发现地址 {} 当前不在本机，已回退为全部网卡",
            selected.as_deref().unwrap_or("")
        ));
    }
    let mut joined: Vec<Ipv4Addr> = Vec::new();
    let join_problems =
        sync_multicast_membership(&socket, &mut joined, &addresses, !restricted);
    log_join_report(&addresses, joined.len(), &join_problems);
    // 发送 announce 用的 socket 按生效网卡各建一个：默认路由可能被 VPN（utun）占着，
    // 只靠一个 socket 发可能根本出不了物理网卡。
    let (mut senders, mut sender_problems) = announce_senders(&addresses, !restricted);
    stats.note_sender_problems(&sender_problems);
    super::logs::info(format!(
        "发现服务启动：监听 UDP {DISCOVERY_PORT} / 组播 224.0.0.167（TTL=1）；HTTP 端口 {http_port}；\
         发现地址 {}（{}）；发送 socket {} 个{}",
        if addresses.is_empty() {
            "（无）".to_string()
        } else {
            addresses.join("、")
        },
        discovery_selection_text(selected.as_deref(), restricted),
        senders.len(),
        if restricted { "" } else { "（含默认出口兜底）" }
    ));
    let mut senders_at = Instant::now();
    let mut addresses_at = Instant::now();
    // 身份兜底的下一次尝试时间（见 IDENTITY_RETRY_INTERVAL）
    let mut identity_retry_at = Instant::now() + IDENTITY_RETRY_INTERVAL;
    // 单播回包 / 心跳用的 socket：不绑网卡，让系统按目的地址选出口
    // （组播在 VPN、防火墙场景下经常只有一个方向通，单播能补上另一个方向）
    let unicast = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok();
    // 子网扫描兜底：组播在虚拟网卡 / 隧道环境下会整段失效（现场连续几小时
    // 收到 0 个 announce），这时靠扫本机网段直连 /info 仍能互相发现。
    // 扫描器写 peer 表；这里用一个标志消费它的结果去推快照。
    let scan_changed = Arc::new(AtomicBool::new(false));
    let _scanner = super::subnet::SubnetScanner::start(
        inner.clone(),
        http_port,
        stop.clone(),
        scan_changed.clone(),
    );

    while !stop.load(Ordering::Relaxed) {
        if scan_changed.swap(false, Ordering::SeqCst) {
            dirty = true;
        }
        // 换网检测：本机 IPv4 集合变了就重建发送网卡并**重新 join 组播**。
        // 只重建发送端是不够的——接收 socket 的成员关系还绑在旧地址上，
        // 现场表现就是「别人看得见我、我看不见别人」。
        if addresses_at.elapsed() >= NET_CHECK_INTERVAL {
            addresses_at = Instant::now();
            let current_raw = local_ipv4_addresses();
            let current_candidates = discovery_addresses_from(&current_raw);
            let current_selected = lock_inner(&inner).settings.discovery_ip.clone();
            let current_addresses =
                effective_discovery_addresses(current_selected.as_deref(), &current_candidates);
            let current_restricted =
                selected_discovery_address(current_selected.as_deref(), &current_candidates)
                    .is_some();
            let selection_changed = current_selected != selected;
            let effective_changed = address_set_changed(&addresses, &current_addresses);
            let raw_changed = address_set_changed(&raw_addresses, &current_raw);
            if selection_changed || effective_changed || raw_changed {
                if raw_changed {
                    super::logs::info(format!(
                        "本机地址变化：{} → {}",
                        if raw_addresses.is_empty() {
                            "（无）".to_string()
                        } else {
                            raw_addresses.join("、")
                        },
                        if current_raw.is_empty() {
                            "（无）".to_string()
                        } else {
                            current_raw.join("、")
                        }
                    ));
                    // 设置页的「本机地址 / 广播地址」候选跟着刷新
                    lock_inner(&inner).local_addresses = current_raw.clone();
                }
                if selection_changed {
                    super::logs::info(format!(
                        "发现地址设置变更：{}",
                        discovery_selection_text(current_selected.as_deref(), current_restricted)
                    ));
                } else if effective_changed
                    && current_selected.as_deref().map(|ip| !ip.trim().is_empty()).unwrap_or(false)
                    && !current_restricted
                {
                    super::logs::warn(format!(
                        "选定的发现地址 {} 当前不在本机，已回退为全部网卡",
                        current_selected.as_deref().unwrap_or("")
                    ));
                }
                if selection_changed || effective_changed {
                    let join_problems = sync_multicast_membership(
                        &socket,
                        &mut joined,
                        &current_addresses,
                        !current_restricted,
                    );
                    log_join_report(&current_addresses, joined.len(), &join_problems);
                    let (new_senders, new_problems) =
                        announce_senders(&current_addresses, !current_restricted);
                    senders = new_senders;
                    sender_problems = new_problems;
                    stats.note_sender_problems(&sender_problems);
                    addresses = current_addresses;
                    senders_at = Instant::now();
                }
                selected = current_selected;
                restricted = current_restricted;
                raw_addresses = current_raw;
                dirty = true;
                if raw_changed {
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
        // 兜底：即使地址没变也定期重建发送 socket（网卡抖动、VPN 抢组播路由）。
        // 仍用当前生效地址，不能重新枚举全部地址把设置里的选择覆盖掉。
        if senders_at.elapsed() >= Duration::from_secs(60) {
            let (new_senders, new_problems) = announce_senders(&addresses, !restricted);
            senders = new_senders;
            sender_problems = new_problems;
            stats.note_sender_problems(&sender_problems);
            senders_at = Instant::now();
        }
        let due = last_announce
            .map(|at| at.elapsed() >= ANNOUNCE_INTERVAL)
            .unwrap_or(true);
        if due {
            let (sent, error) = send_announce(&inner, &senders, &addresses, http_port, group_addr);
            stats.sent += sent as u64;
            if sent == 0 {
                stats.send_failed += 1;
            }
            if let Some(err) = error {
                stats.note_send_error("组播", &err);
                stats.send_failed += 1;
            }
            last_announce = Some(Instant::now());
            // 对已知设备再单播一遍：组播只有一个方向通时，对面也能靠这些包续上 last_seen
            if let Some(socket) = unicast.as_ref() {
                for addr in known_peer_addrs(&inner) {
                    if send_announce_to(&inner, socket, addr, http_port, &addresses) {
                        stats.unicast_sent += 1;
                    }
                }
            }
        }

        match socket.recv_from(&mut buf) {
            Ok((read, source)) => {
                let announce = match Announce::from_json(&buf[..read]) {
                    Ok(announce) if announce.is_valid() => announce,
                    _ => {
                        stats.invalid += 1;
                        let reason = invalid_reason(&buf[..read]);
                        let key = format!("invalid:{reason}");
                        if stats.logged_errors.insert(key) {
                            super::logs::warn(format!(
                                "丢弃来自 {} 的 announce：{reason}",
                                source.ip()
                            ));
                        }
                        continue;
                    }
                };
                stats.recv += 1;
                stats.last_source = Some(source.ip().to_string());
                let self_fingerprint = lock_inner(&inner).settings.fingerprint.clone();
                if announce.fingerprint == self_fingerprint {
                    // 同机开发版 + 安装版会收到自己发的包，属正常；只计数，不刷日志
                    stats.self_skipped += 1;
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
                            if send_announce_to(&inner, socket, addr, http_port, &addresses) {
                                stats.unicast_sent += 1;
                            }
                        }
                        let (sent, error) =
                            send_announce(&inner, &senders, &addresses, http_port, group_addr);
                        stats.sent += sent as u64;
                        if sent == 0 {
                            stats.send_failed += 1;
                        }
                        if let Some(err) = error {
                            stats.note_send_error("回包", &err);
                            stats.send_failed += 1;
                        }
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

        // 每分钟一行「发多少 / 收多少」：日志停了就是线程死了，收到 0 就是包里出不去或没人回，
        // 现场不用抓包也能先分掉这两种情况。
        if stats_at.elapsed() >= STATS_INTERVAL {
            let window = stats_at.elapsed().as_secs();
            let last = match (&stats.last_source, stats.recv) {
                (Some(source), recv) if recv > 0 => format!("，最近来自 {source}"),
                _ => String::new(),
            };
            super::logs::info(format!(
                "发现状态（{}s）：发出 {} 个 announce（失败 {}）、单播 {}；收到 {} 个（无效 {} / 自己 {}）{}",
                window, stats.sent, stats.send_failed, stats.unicast_sent, stats.recv,
                stats.invalid, stats.self_skipped, last
            ));
            stats.reset_window();
            stats_at = Instant::now();
        }
    }

    // 退出前再推一次，面板能立刻看到「设备已清空」
    emit_snapshot(&inner, app.as_ref());
}

/// 为生效的每块网卡建一个 announce 发送 socket。
///
/// 绑到网卡自己的 IPv4 上，并且显式设 `IP_MULTICAST_IF`：只绑源地址不够——
/// Windows 发组播是按路由表选出口的，开着 VPN 时 `224.0.0.0/4` 会走虚拟网卡，
/// announce 根本出不了物理网卡（对端也就永远看不到我们）。
///
/// `allow_default` 仅在有「全部网卡（自动）」时保留默认路由兜底；用户指定了网卡
/// 就不能再兜底，否则广播可能从被排除的 VPN / 虚拟网卡发出去。
fn announce_senders(addresses: &[String], allow_default: bool) -> (Vec<UdpSocket>, Vec<String>) {
    use socket2::{Domain, Protocol, Socket, Type};

    let mut sockets = Vec::new();
    let mut problems: Vec<String> = Vec::new();
    for address in addresses {
        let Ok(ip) = address.parse::<Ipv4Addr>() else {
            continue;
        };
        let socket = match Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP)) {
            Ok(socket) => socket,
            Err(err) => {
                problems.push(format!("{address}：创建 socket 失败（{err}）"));
                continue;
            }
        };
        if let Err(err) = socket.bind(&SocketAddr::from((ip, 0)).into()) {
            problems.push(format!("{address}：绑定失败（{err}）"));
            continue;
        }
        // 出口网卡固定到这块网卡，绕开 VPN 抢走组播路由的问题；
        // 设不上时会退回默认路由（可能进 VPN 隧道），所以必须留痕
        if let Err(err) = socket.set_multicast_if_v4(&ip) {
            problems.push(format!("{address}：IP_MULTICAST_IF 失败（{err}）"));
        }
        let _ = socket.set_multicast_loop_v4(true);
        let _ = socket.set_multicast_ttl_v4(1);
        sockets.push(socket.into());
    }
    if allow_default {
        // 自动模式下始终保留一个走系统默认路由的出口兜底。定址 socket 把
        // IP_MULTICAST_IF 钉在虚拟网卡 / 隧道上时，send_to 会报
        // `No route to host (os error 65)`；现场（Parallels 虚拟机）几块定址
        // socket 全部失败的分钟里，只有这个不绑网卡的 socket 还有机会把 announce
        // 发出物理网卡。具体网卡 socket 在前面，send_announce 仍会逐个尝试。
        match UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)) {
            Ok(socket) => {
                let _ = socket.set_multicast_loop_v4(true);
                let _ = socket.set_multicast_ttl_v4(1);
                sockets.push(socket);
            }
            Err(err) => problems.push(format!("默认出口 socket 创建失败：{err}")),
        }
    }
    if sockets.is_empty() && addresses.is_empty() {
        problems.push("枚举不到本机 IPv4，且默认出口也建不起来".to_string());
    }
    (sockets, problems)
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
) -> (usize, Option<String>) {
    let payload = announce_payload(inner, http_port, addresses);
    let mut sent = 0usize;
    let mut first_error: Option<String> = None;
    for socket in senders {
        // 单块网卡发送失败（网卡刚断开等）不影响其它网卡
        match socket.send_to(payload.as_bytes(), group) {
            Ok(_) => sent += 1,
            Err(err) => {
                if first_error.is_none() {
                    first_error = Some(err.to_string());
                }
            }
        }
    }
    (sent, first_error)
}

/// 单播一份 announce 给某个已知地址（补组播只有一个方向通的情况）
fn send_announce_to(
    inner: &InnerRef,
    socket: &UdpSocket,
    addr: SocketAddr,
    http_port: u16,
    addresses: &[String],
) -> bool {
    let payload = announce_payload(inner, http_port, addresses);
    socket.send_to(payload.as_bytes(), addr).is_ok()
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
        assert_eq!(DISCOVERY_PORT, 53417);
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
                53417,
            )
        };
        assert!(announce.is_valid());
        assert_eq!(announce.port, 53417);
        assert!(!announce.alias.trim().is_empty());
        assert!(!announce.fingerprint.trim().is_empty());
    }
}
