//! Windows 侧的按域名分流实现：NRPT、系统 DNS 缓存扫描、主动解析与动态 `/32` 注入。
//!
//! 为什么单独一个文件：这些代码**只在 Windows 上编译**，里面全是 PowerShell 与 NRPT
//! 语义；和 macOS 的「本机转发器 + `/etc/resolver`」放在同一个文件里，改一边很容易
//! 顺手动到另一边（AGENTS.md §7）。
//!
//! 边界：
//! - 平台无关的规划、账本、注入判定留在 `super`（`split/mod.rs`）；
//! - 这里只做「Windows 上怎么把域名解析变成隧道路由」；
//! - 与 `split/macos.rs` 互不引用。

use super::*;
use std::ffi::c_void;
use ::windows::Win32::Foundation::{ERROR_OBJECT_ALREADY_EXISTS, ERROR_SUCCESS};
use ::windows::Win32::NetworkManagement::IpHelper::{
    CreateIpForwardEntry2, FreeMibTable, GetIpForwardTable2, InitializeIpForwardEntry,
    MIB_IPFORWARD_ROW2, MIB_IPFORWARD_TABLE2,
};
use ::windows::Win32::Networking::WinSock::{AF_INET, IN_ADDR, IN_ADDR_0, SOCKADDR_IN, SOCKADDR_INET};
/// Windows：单次主动解析的超时。内网 DNS 正常是毫秒级，1.5s 足够，
/// 也避免一条不通的上游把整轮解析拖到十几秒。
#[cfg(target_os = "windows")]
const RESOLVE_TIMEOUT: Duration = Duration::from_millis(1500);

/// Windows：按域名解析出来的地址多久刷新一次（服务端可能做轮询/负载均衡）
#[cfg(target_os = "windows")]
const RESOLVE_INTERVAL: Duration = Duration::from_secs(15);

/// Windows：系统 DNS 缓存多久扫一次。
///
/// 回退路径下用户态看不到子域查询，但应用解析过的名字会留在 DNS Client 缓存里；
/// 每 3 秒扫一遍，`DOMAIN-SUFFIX` 的任意子域最多晚 3 秒拿到 `/32` 路由，
/// 而不是「只能解析规则里写死的字面域名」。
#[cfg(target_os = "windows")]
const CACHE_POLL_INTERVAL: Duration = Duration::from_secs(3);

/// 连接后的前这么多轮改用 1 秒间隔扫缓存。
///
/// 现场：连上 30 多秒后第一次访问某个新子域（`api.risencn.com`），应用先解析、
/// 再拿一个还没有路由的地址去连，我们最多要 3 秒后才发现它进了缓存，加上应用
/// 自己的重试退避，体感是「点了之后还要等 5 秒」。刚连上的那分钟正是这种
/// 「第一次访问」最密集的时候，把这段时间的发现间隔压到 1 秒，代价是每分钟多
/// 起 40 次 PowerShell，之后回到 3 秒。
#[cfg(target_os = "windows")]
const FAST_SCAN_ROUNDS: u64 = 60;

/// 就绪后「隧道真的通了」的探测：最多等多久、探哪些端口。
///
/// 443 / 80 是内网服务最常见的入口；探不通不算错误（目标可能用别的端口），
/// 到点就按已连接处理，只记一行日志。
#[cfg(target_os = "windows")]
const USABLE_PROBE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(6);
#[cfg(target_os = "windows")]
const USABLE_PROBE_PORTS: [u16; 2] = [443, 80];
/// 单次探测的连接超时：隧道内 RTT 只有几十毫秒，250 毫秒足够区分「有回应」和
/// 「没回应」。内网地址全不应答时，一整个来回的代价是 3×2×250 毫秒。
#[cfg(target_os = "windows")]
const PROBE_ATTEMPT_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(250);
/// 向 VPN DNS 发一次 UDP 查询最多等多久。隧道内 RTT 只有几十毫秒，400 毫秒足够；
/// 这个探测只是兜底（内网 443/80 都不应答时用），不该抢走通知的时间。
#[cfg(target_os = "windows")]
const PROBE_DNS_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(400);

/// Windows：每扫几次缓存做一轮字面域名的主动解析（15 秒 / 3 秒 = 5）
#[cfg(target_os = "windows")]
const CACHE_ROUNDS_PER_RESOLVE: u64 = 5;

/// Windows：每扫几轮缓存复检一次已注入的 `/32`（路由可能被别的软件删掉）。
/// 复检以外的轮次只装新增地址，不再每 3 秒重装一遍（每条都是一次 PowerShell）。
#[cfg(target_os = "windows")]
const RECONFIRM_ROUNDS: u64 = 5;

/// Windows：一轮解析最多等多久（域名多、并发线程多时兜底）
#[cfg(target_os = "windows")]
const RESOLVE_ROUND_DEADLINE: Duration = Duration::from_secs(5);

/// 后台解析线程主体（Windows）：扫系统 DNS 缓存 + 定期主动解析 -> 注入隧道路由。
#[cfg(target_os = "windows")]
pub(super) fn resolve_loop(
    domains: Vec<String>,
    rules: Vec<DomainRule>,
    server_ips: Vec<Ipv4Addr>,
    memo: DnsMemo,
    upstreams: Vec<SocketAddrV4>,
    tun_dev: String,
    tun_index: u32,
    dynamic: Arc<Mutex<BTreeSet<Ipv4Addr>>>,
    stop: Arc<AtomicBool>,
    ready: Arc<AtomicBool>,
    usable: Arc<AtomicBool>,
    seed: Vec<Ipv4Addr>,
    // 布线期间已经并行解析过已知子域（第 0 轮可以跳过串行解析）
    resolved_early: bool,
    session: VpnSession,
) {
    let mut first = true;
    // 注入失败时只在错误变化时记一行：每 15 秒刷同一条会把 worker.log 冲垮
    let mut last_error = String::new();
    let mut cache_error: Option<String> = None;
    let mut round: u64 = 0;
    // 主动解析的名单 = 规则里的字面域名 + 以前见过、且现在仍然该走隧道的子域。
    // 后者就是用户马上要打开的那几个（cas / api / npm …），只靠缓存扫描的话首批
    // 拿不到它们，通知弹了、页面还要再等几秒。
    let mut resolve_names = domains.clone();
    for sub in session.known_subs() {
        if tunnels_domain(&rules, &sub) && !resolve_names.iter().any(|n| n == &sub) {
            resolve_names.push(sub);
        }
    }
    // 第 0 轮直接用调用方在 flush 之前拍下的缓存快照：缓存刚被清空，这时再扫一遍
    // 只会是空的，白起一次 PowerShell。
    let mut seed = Some(seed);
    loop {
        if stop.load(Ordering::Relaxed) {
            return;
        }
        let mut found: Vec<Ipv4Addr> = seed.take().unwrap_or_default();
        // 回退路径下用户态看不到子域查询，但 DNS Client 的缓存里有应用刚解析过的
        // 名字。每轮扫一遍，`DOMAIN-SUFFIX` 的任意子域也能补进隧道。
        if round > 0 {
            match scan_system_dns_cache(&rules, &server_ips, &dynamic, &memo, &session) {
                Ok(ips) => found.extend(ips),
                Err(e) => {
                    if cache_error.as_deref() != Some(e.as_str()) {
                        session.append_log(&format!(
                            "[分流] 读取系统 DNS 缓存失败：{}（只影响子域自动补路由）",
                            e
                        ));
                        cache_error = Some(e);
                    }
                }
            }
        }
        // 第 0 轮如果布线期间已经并行解析过（`spawn_early_resolve`），这里不再重跑
        // 一遍 1.5 秒的查询：答案已经在 seed 里。
        if round % CACHE_ROUNDS_PER_RESOLVE == 0 && !(round == 0 && resolved_early) {
            found.extend(resolve_all(&resolve_names, &upstreams));
        }
        match sync_dynamic_routes(
            &found,
            tun_index,
            &tun_dev,
            &dynamic,
            &session,
            &server_ips,
            round % RECONFIRM_ROUNDS == 0,
        ) {
            Ok(added) => {
                if !last_error.is_empty() {
                    session.append_log("[分流] 内网地址注入隧道已恢复");
                    last_error.clear();
                }
                if first {
                    session.append_log(&format!(
                        "[分流] 按域名解析：{} 个域名，首批注入 {} 个内网地址；\
                         之后扫系统 DNS 缓存补子域（刚连接的一分钟每秒一次，之后每 {} 秒），\
                         每 {} 秒主动解析一次字面域名",
                        domains.len(),
                        added,
                        CACHE_POLL_INTERVAL.as_secs(),
                        RESOLVE_INTERVAL.as_secs()
                    ));
                    if added == 0 {
                        session.append_log(
                            "[分流] 首批没有拿到可用的内网地址：VPN DNS 可能经隧道不可达，\
                             或这些域名本身没有 A 记录；登录完成后浏览器解析过的子域\
                             会由系统 DNS 缓存补进隧道（最多晚几秒）",
                        );
                    }
                }
            }
            Err(e) => {
                if e != last_error {
                    session.append_log(&format!("[分流] 内网地址注入隧道失败：{}", e));
                    last_error = e;
                }
            }
        }
        first = false;
        // 「就绪」= 首批地址注入**并且**补扫过一轮缓存。第 0 轮只能覆盖「连接前
        // 缓存里已有的 + 记住的子域」；隧道刚起来的那一两秒里，先前连不上的程序
        // 会集中重试解析，这些名字正好落在第 1 轮（不睡，立刻扫）。等这一轮再置
        // 就绪，系统通知才不会比用户真正要的那个地址早（实机 22:34：通知之后
        // 1 秒才发现 cas / api，用户体感就是「通知弹了但还打不开」）。
        if round == 0 {
            // 探测从第 0 轮注入完就开始，和后面那轮补扫并行：地址这时候已经进隧道了，
            // 没必要等补扫跑完再探（实机那 0.8 秒是白等的）。
            spawn_usable_probe(
                Arc::clone(&dynamic),
                upstreams.clone(),
                resolve_names.first().cloned(),
                Arc::clone(&usable),
                Arc::clone(&stop),
                session.clone(),
            );
            // 第一轮补扫要起一次 PowerShell；机器慢的时候这一轮能拖到好几秒，
            // 而它只影响「能不能多补几个 /32」，不该把通知一起扣住（实机 12-01：
            // 这台机器上补扫 4 秒，通知就晚了 4 秒）。超时先置就绪，补扫照常继续，
            // 后到的地址仍然会补注入。
            spawn_ready_escape(Arc::clone(&ready), Arc::clone(&stop), session.clone());
        }
        if round == 1 {
            ready.store(true, Ordering::Relaxed);
        }
        round += 1;
        // 第 0 轮之后不睡：第 1 轮紧接着跑，别为了等一个扫描周期把就绪往后拖 1 秒。
        let interval = if round <= 1 {
            Duration::ZERO
        } else if round <= FAST_SCAN_ROUNDS {
            Duration::from_secs(1)
        } else {
            CACHE_POLL_INTERVAL
        };
        // 分片睡眠：teardown 时最多 200ms 就能退出，不用等满一个扫描周期
        let deadline = std::time::Instant::now() + interval;
        while std::time::Instant::now() < deadline {
            if stop.load(Ordering::Relaxed) {
                return;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }
}

/// 第一轮补扫最多等多久就先置就绪。
///
/// 600 毫秒：第 0 轮的首批地址来自原生缓存直查（毫秒级），而第 1 轮是后台那条
/// PowerShell 全表扫描（实机约 1 秒）。等它跑完再弹通知，等于让用户为一圈后台
/// 补扫多等 1 秒；先置就绪，补扫结果照样会随后补注入（最多晚几百毫秒）。
#[cfg(target_os = "windows")]
const READY_ESCAPE_AFTER: std::time::Duration = std::time::Duration::from_millis(600);

/// 兜底：第一轮补扫没在 [`READY_ESCAPE_AFTER`] 内跑完，就先按已注入的地址置就绪。
///
/// 正常机器上补扫几百毫秒就回来了，这里不会抢跑；只有 PowerShell 特别慢的机器
/// 才会走到，避免「地址早就注入了，通知还在等一次缓存扫描」。
#[cfg(target_os = "windows")]
fn spawn_ready_escape(ready: Arc<AtomicBool>, stop: Arc<AtomicBool>, session: VpnSession) {
    let _ = std::thread::Builder::new()
        .name("ws-vpn-ready".to_string())
        .spawn(move || {
            let deadline = std::time::Instant::now() + READY_ESCAPE_AFTER;
            while std::time::Instant::now() < deadline {
                if stop.load(Ordering::Relaxed) {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            if !ready.swap(true, Ordering::Relaxed) {
                session.append_log(&format!(
                    "[就绪] 第一轮补扫 {} 毫秒还没回来，先按已注入的地址置就绪（补扫结果仍会补注入）",
                    READY_ESCAPE_AFTER.as_millis()
                ));
            }
        });
}

/// 一次 TCP 探测的结论。
#[derive(Debug, PartialEq, Eq)]
enum ProbeOutcome {
    /// 连上了。
    Connected,
    /// 对端回了 RST（端口没监听）：包能出去也能回来，隧道就是通的。
    Rejected,
    /// 超时 / 无路由 / 其他错误：这条地址暂时证明不了什么。
    NoAnswer,
}

/// 判断一次探测能不能证明「隧道通了」。
///
/// 关键在 `ConnectionRefused`：它意味着握手包经过隧道到了对端、对端回了 RST。
/// 端口没监听不代表路不通；只把「连上」当成功，内网服务不落在 443/80 的现场就得
/// 每次连接白等满 6 秒（实机 12-01：通知因此晚了 8 秒）。
fn classify_probe(result: &std::io::Result<std::net::TcpStream>) -> ProbeOutcome {
    match result {
        Ok(_) => ProbeOutcome::Connected,
        Err(err) if err.kind() == std::io::ErrorKind::ConnectionRefused => ProbeOutcome::Rejected,
        Err(_) => ProbeOutcome::NoAnswer,
    }
}

/// 首批地址注入之后探一次「隧道真的通了没有」。
///
/// 路由装进内核 ≠ 能收发：服务端的回程路由、NAT 会话、目标端口没起来，任何一种
/// 都会让「通知已连接、页面转圈」重复出现。这里对**已经注入隧道的内网地址**做
/// 一次真实 TCP 连接（443 / 80，都是内网服务最常见的入口），连上就算可用。
///
/// 探测只决定通知何时发：超时也置可用，只记一行日志 —— 目标可能确实不监听
/// 这两个端口，不能让通知永久卡住。
#[cfg(target_os = "windows")]
fn spawn_usable_probe(
    dynamic: Arc<Mutex<BTreeSet<Ipv4Addr>>>,
    upstreams: Vec<SocketAddrV4>,
    probe_name: Option<String>,
    usable: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    session: VpnSession,
) {
    let _ = std::thread::Builder::new()
        .name("ws-vpn-probe".to_string())
        .spawn(move || {
            let started = std::time::Instant::now();
            let deadline = started + USABLE_PROBE_TIMEOUT;
            loop {
                let targets: Vec<Ipv4Addr> = dynamic
                    .lock()
                    .map(|set| set.iter().copied().collect())
                    .unwrap_or_default();
                for ip in &targets {
                    for port in USABLE_PROBE_PORTS {
                        if let Some((port, outcome)) = probe_one(*ip, port) {
                            session.append_log(&probe_ok_message(&outcome, ip, port, started));
                            usable.store(true, Ordering::Relaxed);
                            return;
                        }
                    }
                }
                // 内网地址都不应答（端口没开、主机没起、防火墙丢包）时，退一步证明
                // 「隧道本身通不通」：直接向 VPN DNS 发一次 UDP 查询，只要收到一个
                // 应答（NXDOMAIN 也算）就说明包出去又回来了。
                //
                // 不能用 TCP 连 53：实机 12-02 这条路上 TCP 握手一个包都收不到
                // （UDP 查询却一直正常），拿它当探针只能白等满 6 秒。
                if let Some(name) = probe_name.as_deref() {
                    if dns_answers(name, &upstreams, PROBE_DNS_TIMEOUT) {
                        session.append_log(&format!(
                            "[就绪] 隧道真的通了：VPN DNS {:?} 应答了 {} 的查询（首批地址注入后 {} 毫秒），随后置就绪并通知",
                            upstreams,
                            name,
                            started.elapsed().as_millis()
                        ));
                        usable.store(true, Ordering::Relaxed);
                        return;
                    }
                }
                if stop.load(Ordering::Relaxed) {
                    return;
                }
                if std::time::Instant::now() >= deadline {
                    session.append_log(&format!(
                        "[就绪] {} 秒内既没探通内网 443/80，也没收到 VPN DNS 的应答，先按已连接处理",
                        USABLE_PROBE_TIMEOUT.as_secs()
                    ));
                    usable.store(true, Ordering::Relaxed);
                    return;
                }
                std::thread::sleep(Duration::from_millis(300));
            }
        });
}

/// 向 VPN DNS 发一次 A 查询，只关心「有没有应答」。
///
/// NXDOMAIN / NOERROR 都算通：包能出隧道、应答能回来，隧道就是活的。名字本身有没有
/// A 记录与此无关（`risencn.com` 本身就没有，实测每次都空手而归）。
fn dns_answers(name: &str, upstreams: &[SocketAddrV4], timeout: Duration) -> bool {
    let id = query_id(name);
    let Some(query) = dns_client::build_query(name, id) else {
        return false;
    };
    let Ok(socket) = std::net::UdpSocket::bind("0.0.0.0:0") else {
        return false;
    };
    let _ = socket.set_read_timeout(Some(timeout));
    let mut buf = [0u8; 512];
    for upstream in upstreams {
        if socket.send_to(&query, upstream).is_err() {
            continue;
        }
        let Ok((len, _)) = socket.recv_from(&mut buf) else {
            continue;
        };
        if dns_client::is_response_to(&buf[..len], id) {
            return true;
        }
    }
    false
}

/// 探一次；能证明隧道通就返回端口和结论，不能就 `None`。
fn probe_one(ip: Ipv4Addr, port: u16) -> Option<(u16, ProbeOutcome)> {
    let addr = SocketAddrV4::new(ip, port);
    let result = std::net::TcpStream::connect_timeout(&addr.into(), PROBE_ATTEMPT_TIMEOUT);
    match classify_probe(&result) {
        ProbeOutcome::NoAnswer => None,
        outcome => Some((port, outcome)),
    }
}

fn probe_ok_message(
    outcome: &ProbeOutcome,
    ip: &Ipv4Addr,
    port: u16,
    started: std::time::Instant,
) -> String {
    let elapsed = started.elapsed().as_millis();
    match outcome {
        ProbeOutcome::Rejected => format!(
            "[就绪] 隧道真的通了：{ip}:{port} 回了拒绝（端口没监听，但回包证明链路可用，首批地址注入后 {elapsed} 毫秒），随后置就绪并通知"
        ),
        _ => format!(
            "[就绪] 隧道真的通了：{ip}:{port} 已能连接（首批地址注入后 {elapsed} 毫秒），随后置就绪并通知"
        ),
    }
}

/// 缓存里的每一条（含直连例外的）都先进 [`DnsMemo`]：回退路径没有转发器，
/// 热更新又会在 teardown 里清空 DNS Client 缓存（`Clear-DnsClientCache`），
/// 只靠「等应用重新查询」的话删掉例外又要等到重连；记下账才能在重新布线时
/// 立刻补注入。
#[cfg(target_os = "windows")]
pub(super) fn scan_system_dns_cache(
    rules: &[DomainRule],
    server_ips: &[Ipv4Addr],
    dynamic: &Arc<Mutex<BTreeSet<Ipv4Addr>>>,
    memo: &DnsMemo,
    session: &VpnSession,
) -> Result<Vec<Ipv4Addr>, String> {
    let value = crate::winps::run_json(&build_dns_cache_script())?;
    Ok(apply_cache_entries(
        value, rules, server_ips, dynamic, memo, session,
    ))
}

/// 布线时用：先取缓存快照、再清缓存，**一次 PowerShell 干完**。
///
/// 拆成两次的唯一意义是「先扫描再清空」，而两次进程启动在实机上就是 2~4 秒。
/// 顺序照样成立：脚本里先 `$c = Get-…`，再 `Clear-DnsClientCache`，最后序列化 `$c`。
#[cfg(target_os = "windows")]
pub(super) fn scan_cache_then_flush(
    rules: &[DomainRule],
    server_ips: &[Ipv4Addr],
    dynamic: &Arc<Mutex<BTreeSet<Ipv4Addr>>>,
    memo: &DnsMemo,
    session: &VpnSession,
) -> Result<Vec<Ipv4Addr>, String> {
    let value = crate::winps::run_json(&build_dns_cache_and_flush_script())?;
    Ok(apply_cache_entries(
        value, rules, server_ips, dynamic, memo, session,
    ))
}

// `dnsapi.dll` 的两个函数：只声明用得到的两个，不引 `windows` crate 的 Dns 模块。
//
// 为什么不用 crate 的绑定：打开 `Win32_NetworkManagement_Dns` feature 后，单测
// 二进制在启动阶段就 `STATUS_ENTRYPOINT_NOT_FOUND`（加载器解析导入表失败，整份
// 测试都跑不起来），为此只在这里手写两个声明，导入表里就只有这两个导出。
#[cfg(target_os = "windows")]
#[link(name = "dnsapi")]
extern "system" {
    fn DnsQuery_W(
        name: *const u16,
        wtype: u16,
        options: u32,
        extra: *const std::ffi::c_void,
        results: *mut *mut DnsRecord,
        reserved: *mut *mut std::ffi::c_void,
    ) -> i32;
    fn DnsFree(records: *const std::ffi::c_void, free_type: i32);
}

/// `DNS_RECORD` 的前半段（x64：`Data` 之前固定 32 字节）。
#[cfg(target_os = "windows")]
#[repr(C)]
struct DnsRecord {
    next: *mut DnsRecord,
    name: *mut u8,
    wtype: u16,
    wlength: u16,
    flags: u32,
    ttl: u32,
    reserved: u32,
    /// 联合体：A 记录时头 4 字节就是地址
    data: DnsRecordData,
}

#[cfg(target_os = "windows")]
#[repr(C)]
#[derive(Clone, Copy)]
struct DnsRecordData {
    a_ip: u32,
}

#[cfg(target_os = "windows")]
const DNS_TYPE_A: u16 = 1;
/// 只查本地缓存，不向服务器发查询（文档化的 `DNS_QUERY_NO_WIRE_QUERY`）
#[cfg(target_os = "windows")]
const DNS_QUERY_NO_WIRE_QUERY: u32 = 0x0000_0010;
/// 不走 NetBIOS 名字解析
#[cfg(target_os = "windows")]
const DNS_QUERY_NO_NETBT: u32 = 0x0000_0080;
#[cfg(target_os = "windows")]
const DNS_FREE_TYPE_RECORD_LIST: i32 = 1;

/// 从系统 DNS 缓存里读一个名字的 A 记录，**不发网络查询**。
///
/// `DNS_QUERY_NO_WIRE_QUERY` 是文档化的标志（「只用本地缓存」），名字不在缓存里时
/// 直接返回 `DNS_ERROR_RCODE_NAME_ERROR`，所以既不会拖慢连接也不会误触发查询。
///
/// 用来替掉布线时那次 `Get-DnsClientCache` 全表导出：那个 PowerShell 实机 1 秒，
/// 而这里按名字查已知子域是毫秒级。
#[cfg(target_os = "windows")]
fn dns_cache_lookup(name: &str) -> Option<Ipv4Addr> {
    let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    let mut records: *mut DnsRecord = std::ptr::null_mut();
    let options = DNS_QUERY_NO_WIRE_QUERY | DNS_QUERY_NO_NETBT;
    let rc = unsafe {
        DnsQuery_W(
            wide.as_ptr(),
            DNS_TYPE_A,
            options,
            std::ptr::null(),
            &mut records,
            std::ptr::null_mut(),
        )
    };
    // 0 = ERROR_SUCCESS；负数（DNS_ERROR_*）表示缓存里没有或查询失败
    if rc != 0 || records.is_null() {
        return None;
    }
    let mut found = None;
    let mut cur = records;
    while !cur.is_null() {
        let record = unsafe { &*cur };
        if record.wtype == DNS_TYPE_A {
            let bytes = record.data.a_ip.to_ne_bytes();
            found = Some(Ipv4Addr::new(bytes[0], bytes[1], bytes[2], bytes[3]));
            break;
        }
        cur = record.next;
    }
    unsafe { DnsFree(records as *const std::ffi::c_void, DNS_FREE_TYPE_RECORD_LIST) };
    found
}
/// 缓存条目 → 「该进隧道的地址」，顺手记下子域名（两条路径共用）。
fn apply_cache_entries(
    value: serde_json::Value,
    rules: &[DomainRule],
    server_ips: &[Ipv4Addr],
    dynamic: &Arc<Mutex<BTreeSet<Ipv4Addr>>>,
    memo: &DnsMemo,
    session: &VpnSession,
) -> Vec<Ipv4Addr> {
    let known: BTreeSet<Ipv4Addr> = dynamic.lock().map(|set| set.clone()).unwrap_or_default();
    let mut out: Vec<Ipv4Addr> = Vec::new();
    for (name, ip) in parse_dns_cache(value) {
        if covered_by_rules(rules, &name) {
            record_answers(memo, &name, &[ip]);
        }
        if !tunnels_domain(rules, &name) || !injectable(ip, server_ips) {
            continue;
        }
        // 已经在 dynamic 里的地址也要返回：sync_dynamic_routes 每轮对「本轮所有
        // 地址」重跑一次幂等的 ensure，别的软件删掉某条子域 /32 时才能补回来。
        // 只把「首次发现」的映射写日志，避免每轮刷同一行。
        if out.contains(&ip) {
            continue;
        }
        if !known.contains(&ip) {
            session.append_log(&format!(
                "[分流] 系统 DNS 缓存发现子域 {} -> {}，补注入隧道",
                name, ip
            ));
            // 记下名字：下一次连接先主动解析一遍，用户第一个点击就不用再等这一圈
            let _ = session.remember_sub(&name);
        }
        out.push(ip);
    }
    out
}

/// 扫缓存的 PowerShell：只要 A 记录（Type=1），字段固定是 `Entry` / `Data`。
#[cfg(target_os = "windows")]
pub(super) fn build_dns_cache_script() -> String {
    "ConvertTo-Json -InputObject @(Get-DnsClientCache -ErrorAction SilentlyContinue | \
     Where-Object { $_.Type -eq 1 } | Select-Object Entry,Data) -Compress"
        .to_string()
}

/// 扫描 + 清空缓存的合成脚本：`Get-…` 的结果先留在 `$c` 里，清完再输出。
#[cfg(target_os = "windows")]
pub(super) fn build_dns_cache_and_flush_script() -> String {
    "$c = @(Get-DnsClientCache -ErrorAction SilentlyContinue | \
     Where-Object { $_.Type -eq 1 } | Select-Object Entry,Data); \
     Clear-DnsClientCache -ErrorAction SilentlyContinue; \
     ConvertTo-Json -InputObject $c -Compress"
        .to_string()
}

/// 并发解析所有域名，等一轮的结果（Windows）。
#[cfg(target_os = "windows")]
pub(super) fn resolve_all(domains: &[String], upstreams: &[SocketAddrV4]) -> Vec<Ipv4Addr> {
    use std::sync::mpsc;
    let (tx, rx) = mpsc::channel();
    let mut pending = 0usize;
    for domain in domains {
        let tx = tx.clone();
        let name = domain.clone();
        let upstreams = upstreams.to_vec();
        // 一个域名一个线程：单个域名超时不会把后面的域名一起拖住
        std::thread::spawn(move || {
            let ips = query_a_records(&name, &upstreams);
            let _ = tx.send(ips);
        });
        pending += 1;
    }
    drop(tx);
    let mut out: Vec<Ipv4Addr> = Vec::new();
    let deadline = std::time::Instant::now() + RESOLVE_ROUND_DEADLINE;
    while pending > 0 {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        if left.is_zero() {
            break;
        }
        match rx.recv_timeout(left) {
            Ok(ips) => {
                out.extend(ips);
                pending -= 1;
            }
            Err(_) => break,
        }
    }
    out
}

/// 直接向 VPN DNS 发一个 A 查询（Windows）。
///
/// 不走系统解析器：这里要的就是「隧道那头的答案」，系统解析器此时由 NRPT 接管，
/// 再走 `getaddrinfo` 会把查询绕回 DNS Client，既拿不到刚解析的地址，也可能递归。
#[cfg(target_os = "windows")]
pub(super) fn query_a_records(name: &str, upstreams: &[SocketAddrV4]) -> Vec<Ipv4Addr> {
    let id = query_id(name);
    let Some(query) = dns_client::build_query(name, id) else {
        return Vec::new();
    };
    let Ok(socket) = UdpSocket::bind("0.0.0.0:0") else {
        return Vec::new();
    };
    let _ = socket.set_read_timeout(Some(RESOLVE_TIMEOUT));
    let mut buf = [0u8; 4096];
    for upstream in upstreams {
        if socket.send_to(&query, upstream).is_err() {
            continue;
        }
        let Ok((len, _)) = socket.recv_from(&mut buf) else {
            continue;
        };
        if dns_client::is_response_to(&buf[..len], id) {
            return dns_client::parse_a_records(&buf[..len]);
        }
    }
    Vec::new()
}

/// 查询 ID：域名哈希 + 纳秒，避免同一域名在同一毫秒内重复时撞 ID。
#[cfg(target_os = "windows")]
pub(super) fn query_id(name: &str) -> u16 {
    let mut hash = 0x811c9dc5u32;
    for byte in name.as_bytes() {
        hash ^= *byte as u32;
        hash = hash.wrapping_mul(0x0100_0193);
    }
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    (hash ^ nanos) as u16
}

/// 把一批解析出来的地址装成隧道路由，返回本次新增几个（Windows）。
///
/// 每轮都把「本轮所有地址」交给 `ensure_onlink_routes`（幂等）：这样即使路由被
/// 别的软件删掉，下一轮也会补回来，而不是因为集合里已有这个 IP 就永远不管它。
#[cfg(target_os = "windows")]
pub(super) fn sync_dynamic_routes(
    found: &[Ipv4Addr],
    tun_index: u32,
    tun_dev: &str,
    dynamic: &Arc<Mutex<BTreeSet<Ipv4Addr>>>,
    session: &VpnSession,
    server_ips: &[Ipv4Addr],
    recheck: bool,
) -> Result<usize, String> {
    let mut wanted: Vec<Ipv4Addr> = Vec::new();
    for ip in found {
        if injectable(*ip, server_ips) && !wanted.contains(ip) {
            wanted.push(*ip);
        }
    }
    if wanted.is_empty() {
        return Ok(0);
    }
    let before: BTreeSet<Ipv4Addr> = dynamic.lock().map(|set| set.clone()).unwrap_or_default();
    // 集合没变、又不是复检轮：没必要每 3 秒把同样的 /32 重装一遍（每条都是一次
    // PowerShell）。复检留着是因为路由可能被别的软件删掉，见上面的说明。
    let changed = wanted.iter().any(|ip| !before.contains(ip));
    if !changed && !recheck {
        return Ok(0);
    }
    let cidrs: Vec<String> = wanted.iter().map(|ip| format!("{}/32", ip)).collect();
    route::ensure_onlink_routes(&cidrs, tun_index, 1)?;
    let mut added = 0usize;
    if let Ok(mut set) = dynamic.lock() {
        for ip in wanted {
            if set.insert(ip) && !before.contains(&ip) {
                added += 1;
                session.append_log(&format!("[分流] 内网 IP {} 已注入隧道 {}", ip, tun_dev));
            }
        }
    }
    Ok(added)
}

/// 按 PID 查进程名。查不到就不给名字，日志里退回 `pid N`。
#[cfg(target_os = "windows")]
pub(super) fn process_names(pids: &[u32]) -> std::collections::HashMap<u32, String> {
    use std::collections::HashMap;

    let mut names = HashMap::new();
    let list = pids
        .iter()
        .map(|pid| pid.to_string())
        .collect::<Vec<_>>()
        .join(",");
    let script = format!(
        "Get-Process -Id {} -ErrorAction SilentlyContinue | \
         Select-Object Id,ProcessName | ConvertTo-Json -Compress",
        list
    );
    let Ok(text) = crate::winps::run(&script) else {
        return names;
    };
    let Ok(json) = crate::winps::parse_json(&text) else {
        return names;
    };
    for item in crate::winps::json_array(json) {
        let id = item.get("Id").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
        let name = item
            .get("ProcessName")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if id != 0 && !name.is_empty() {
            names.insert(id, name);
        }
    }
    names
}

// ======================= SplitTunnel 的 Windows 实现 =======================
//
// 平台方法放在这里而不是 `split/mod.rs`：改 NRPT / 缓存扫描时不该让 macOS 的文件
// 出现在 diff 里。字段可见性由子模块继承，不需要额外的 getter。
impl SplitTunnel {
    /// Windows：把所有隧道路由合成一次 PowerShell 下发。
    ///
    /// 每条路由单独起一次 `powershell.exe` 在实机上要 0.9~2.4 秒（进程启动占大头），
    /// 固定路由 + IP 规则通常 3~6 条，就是 3~5 秒，全压在「点连接到能用」的路上。
    /// `ensure_onlink_routes` 把「查存在性 + 缺哪条补哪条」写进同一个脚本，一次进程
    /// 干完；脚本是幂等的，热更新时重复调用也不会重复加路由。
    ///
    /// 整批失败才退回逐条：那样才能定位到具体哪条装不上（单条失败不拖累其它规则）。
    pub(super) fn apply_tunnel_routes_batch(
        &mut self,
        dns: &[String],
        rules: &[String],
        session: &VpnSession,
    ) -> BTreeMap<String, String> {
        let mut failed = BTreeMap::new();
        let mut all: Vec<String> = dns.iter().cloned().collect();
        all.extend(rules.iter().cloned());
        if all.is_empty() {
            return failed;
        }
        let index = self.tun_index();
        // 先走 Win32：`CreateIpForwardEntry2` 一条几十微秒，整批毫秒级；以前这次
        // PowerShell 在实机要 2 秒。失败（老系统 / 接口还没 up / 权限异常）就退回
        // 下面原来的脚本路径，行为与以前一致。
        match ensure_onlink_routes_native(&all, index, 1) {
            Ok(()) => return failed,
            Err(e) => session.append_log(&format!(
                "[分流] 原生下发 {} 条隧道路由失败：{}；退回 PowerShell 脚本",
                all.len(),
                e
            )),
        }
        match crate::vpn::route::ensure_onlink_routes(&all, index, 1) {
            Ok(()) => {}
            Err(e) => {
                session.append_log(&format!(
                    "[分流] 批量下发 {} 条隧道路由失败：{}；改为逐条重试",
                    all.len(),
                    e
                ));
                for cidr in &all {
                    if let Err(err) = crate::vpn::route::ensure_onlink_routes(
                        std::slice::from_ref(cidr),
                        index,
                        1,
                    ) {
                        failed.insert(cidr.clone(), err);
                    }
                }
            }
        }
        failed
    }

    /// Windows：NRPT 直接指向 VPN DNS，不用本机转发器（也不占 53）。
    ///
    /// 原设计是「NRPT 指向本机转发器 → 转发器按应答装 `/32` → 再回包」，这样
    /// `DOMAIN-SUFFIX` 的任意子域都能在应用拿到地址之前完成布线。实测这条路在
    /// Windows 上走不通：NRPT 写 `127.0.0.1` / `127.0.0.2` 都能写进去，但 DNS
    /// Client 不会把查询送到回环地址（两次实机探针各 2.5 秒零查询），只能回退。
    /// 既然后者必然退化，不如一开始就不绑 53：Clash / dnsmasq / AdGuard 继续
    /// 用着它们的 53，`-vpn` 也不会在连接瞬间和它们抢端口。
    ///
    /// 代价是子域路由依赖「扫系统 DNS 缓存 + 主动解析」补齐，首个请求可能失败一次
    /// （日志与 `docs/features.md` 都写明了）。
    pub(super) fn install_windows_resolver(&mut self, session: &VpnSession) -> Result<(), String> {
        session.append_log(
            "[分流] 不用本机转发器：Windows DNS Client 不把指向回环地址的 NRPT 查询送出来\
             （实测 127.0.0.1 / 127.0.0.2 都收不到），也不占用 53 端口；\
             改走「NRPT 直连 VPN DNS + 后台解析」",
        );

        // NRPT 直接指向 VPN DNS：用户态看不到子域查询，只能靠后台主动解析 +
        // 扫系统 DNS 缓存补齐子域路由。
        match self.apply_nrpt(session, &self.vpn_dns.clone()) {
            Ok(count) if count > 0 => {
                self.nrpt_installed = true;
                session.append_log(&format!(
                    "[分流] 已写好 {} 条 NRPT 规则（域名 + 前导点子域后缀），命中即交给 VPN DNS {:?}；\
                     子域地址从系统 DNS 缓存补齐",
                    count, self.vpn_dns
                ));
                Ok(())
            }
            Ok(_) => {
                // 计数器为 0 有可能是脚本输出没解析出来；再用一次列表确认，避免误判。
                if crate::vpn::win_dns::installed_domains()
                    .map(|domains| domains.is_empty())
                    .unwrap_or(true)
                {
                    Err("NRPT 规则一条都没写进去：域名交给 VPN DNS 的布线没有生效".to_string())
                } else {
                    self.nrpt_installed = true;
                    session.append_log(&format!(
                        "[分流] 已为 {} 个域名配置按域名解析（NRPT），命中即交给 VPN DNS {:?}",
                        self.domains.len(),
                        self.vpn_dns
                    ));
                    Ok(())
                }
            }
            Err(e) => {
                // 退而求其次：把 VPN DNS 配到隧道网卡上。这样内网域名至少能解析，
                // 代价是这台机器所有 DNS 都可能经隧道（NRPT 只覆盖列出的域名）。
                match crate::vpn::win_dns::set_interface_dns(self.tun_index(), &self.vpn_dns) {
                    Ok(()) => {
                        self.adapter_dns_fallback = true;
                        session.append_log(&format!(
                            "[分流] 按域名解析（NRPT）不可用：{}；已退回「只给隧道网卡配 DNS」{}，\
                             内网域名仍可解析，但公共域名也可能走 VPN DNS",
                            e, self.tun_dev
                        ));
                        Ok(())
                    }
                    Err(e2) => Err(format!(
                        "按域名解析（NRPT）配置失败：{}；退回隧道网卡 DNS 也失败：{}",
                        e, e2
                    )),
                }
            }
        }
    }
    /// 一条 PowerShell 删完本会话注入隧道的所有路由（动态 `/32` + 固定路由）。
    ///
    /// 逐条删是 6~8 次进程（每次 1 秒上下），而关机/重启前我们只买得到几秒预算
    /// （Windows 给应用的终止时间默认 5 秒），实测那样几乎必然超时 —— 等于关机时
    /// 一条路由都没撤掉，全靠下次开机兜底。这里按「先查存在再删」同一套幂等写法
    /// 合并成一次调用。
    ///
    /// 只删挂在隧道网卡上的那几条：同样前缀在物理网卡上的路由不碰。
    pub(super) fn teardown_tunnel_routes(&mut self, nrpt: bool) {
        let mut cidrs: Vec<String> = Vec::new();
        if let Ok(dynamic) = self.dynamic.lock() {
            for ip in dynamic.iter() {
                cidrs.push(format!("{}/32", ip));
            }
        }
        cidrs.extend(self.static_routes.iter().cloned());
        // 删路由和删 NRPT 合成**一次** PowerShell：用户机上每多起一个进程就是
        // 1.5～3.6 秒，而这两件事本来就能在同一个进程里做完。
        let mut script = String::new();
        if !cidrs.is_empty() {
            script.push_str(&teardown_routes_script(&cidrs, self.tun_index()));
        }
        if nrpt {
            if !script.is_empty() {
                script.push_str("; ");
            }
            script.push_str(&crate::vpn::win_dns::build_remove_script());
        }
        if script.is_empty() {
            return;
        }
        // 收工阶段：删不掉也不能把断开卡住，下次开机 `cleanup_stale` 还会再扫一遍。
        let _ = crate::winps::run(&script);
    }
    /// 写 NRPT（命名空间与服务器都没变就跳过重写），写完校验，缺失时重写一次。
    ///
    /// 每次连接都「删光再写」会让 DNS 客户端在删除与新增之间读到半张策略表；
    /// 这里只在规则真的变了时才重写，并把系统实际存下来的值记进日志。
    ///
    /// 判等必须带 `NameServers`：服务端换过 DNS、或上次写的是另一组服务器时，
    /// 命名空间一样但服务器不一样；只看命名空间会跳过重写，NRPT 还指着旧地址。
    pub(super) fn apply_nrpt(&mut self, session: &VpnSession, servers: &[Ipv4Addr]) -> Result<usize, String> {
        let wanted: Vec<(String, Vec<Ipv4Addr>)> = crate::vpn::win_dns::desired_namespaces(&self.domains)
            .into_iter()
            .map(|namespace| (namespace, servers.to_vec()))
            .collect();
        // 本次连接第一次写：worker 启动时的 cleanup_stale 已经把我们自己的规则全删了，
        // 没必要先起一次 PowerShell 去读（实机 1.3 秒）。只有同一实例里再进来（热更新 /
        // 重连）才需要判等——那时规则还在，能省掉一次无谓的重写。
        if self.nrpt_written {
            let installed = crate::vpn::win_dns::installed_rules().unwrap_or_default();
            if crate::vpn::win_dns::rules_cover(&wanted, &installed) {
                session.append_log(&format!(
                    "[分流] NRPT 规则未变（{} 条，指向 {:?}），跳过重写",
                    wanted.len(),
                    servers
                ));
                return Ok(wanted.len());
            }
        }
        // 写和校验在同一个 PowerShell 里完成（见 `apply_and_list_rules`）：现场出现过
        // 「写入返回成功、实际没生效」，这一步不能省，但也不用再单独起一次进程去读。
        // 先把「连接前应用已经解析过」的地址从系统缓存里直接读出来（原生查询，
        // 毫秒级）。脚本随后的 NRPT 写入会清空缓存，晚一步这些地址就没了 ——
        // Windows 没有本机转发器，系统缓存是首批 `/32` 的唯一来源。
        if self.pre_connect_seed.is_none() {
            self.pre_connect_seed = Some(self.collect_cached_seed(session));
        }
        // 紧接着那次 PowerShell 实机 1.5～3.6 秒，而隧道此时已经通了（路由先装好）：
        // 并行把已知子域问一遍 VPN DNS，脚本回来时答案已经在手，省掉串行的 1.5 秒。
        if self.early_resolve.is_none() {
            self.early_resolve = Some(self.spawn_early_resolve(session));
        }
        let (mut count, after) = crate::vpn::win_dns::apply_and_list_rules(&self.domains, servers)?;
        self.nrpt_written = true;
        if count > 0 && !crate::vpn::win_dns::rules_cover(&wanted, &after) {
            session.append_log(&format!(
                "[分流] NRPT 写完后规则不完整（现有 {:?}），重写一次",
                after
            ));
            count = crate::vpn::win_dns::apply_namespace_rules(&self.domains, servers)?;
        }
        Ok(count)
    }
    /// 连接前系统缓存里已经有的内网地址：已知子域 + 规则域名逐个直查缓存。
    ///
    /// 原来这一步是 `Get-DnsClientCache` 全表导出（实机 1 秒）；改成按名字查缓存
    /// 之后是毫秒级，而且只读我们要的那几十个名字。过滤 / 记 memo / 打日志都复用
    /// `apply_cache_entries`，行为与全表扫描一致。
    fn collect_cached_seed(&mut self, session: &VpnSession) -> Vec<Ipv4Addr> {
        let mut names: Vec<String> = self.domains.clone();
        for sub in session.known_subs() {
            if !names.iter().any(|item| item == &sub) {
                names.push(sub);
            }
        }
        if names.is_empty() {
            return Vec::new();
        }
        let started = std::time::Instant::now();
        let mut entries: Vec<serde_json::Value> = Vec::new();
        for name in &names {
            if let Some(ip) = dns_cache_lookup(name) {
                entries.push(serde_json::json!({ "Entry": name, "Data": ip.to_string() }));
            }
        }
        if entries.is_empty() {
            return Vec::new();
        }
        let out = apply_cache_entries(
            serde_json::Value::Array(entries),
            &self.rules,
            &self.server_ips,
            &self.dynamic,
            &self.memo,
            session,
        );
        session.append_log(&format!(
            "[分流] 连接前缓存里有 {} 个内网地址可用（{} 个已知域名，{} 毫秒）",
            out.len(),
            names.len(),
            started.elapsed().as_millis()
        ));
        out
    }

    /// 布线期间并行做一次「主动解析已知子域」，结果由 `windows_seed` 收口。
    ///
    /// 隧道接口配置完、隧道路由装好之后就能查了，不必等 NRPT 那个 PowerShell 结束。
    fn spawn_early_resolve(
        &self,
        session: &VpnSession,
    ) -> std::sync::mpsc::Receiver<Vec<Ipv4Addr>> {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut names: Vec<String> = self.domains.clone();
        for sub in session.known_subs() {
            if !names.iter().any(|item| item == &sub) {
                names.push(sub);
            }
        }
        let upstreams: Vec<SocketAddrV4> =
            self.vpn_dns.iter().map(|ip| SocketAddrV4::new(*ip, 53)).collect();
        std::thread::spawn(move || {
            let ips = if names.is_empty() || upstreams.is_empty() {
                Vec::new()
            } else {
                resolve_all(&names, &upstreams)
            };
            let _ = tx.send(ips);
        });
        rx
    }

    /// 布线用的首批内网地址：优先用 `apply_nrpt` 里预取好的结果。
    ///
    /// 没有快照（NRPT 走了别的分支、或热更新时跳过重写）才单独跑一次「扫描 + 清空」。
    pub(super) fn windows_seed(&mut self, session: &VpnSession) -> Vec<Ipv4Addr> {
        if self.pre_connect_seed.is_some() || self.early_resolve.is_some() {
            let mut seed = self.pre_connect_seed.take().unwrap_or_default();
            if let Some(rx) = self.early_resolve.take() {
                match rx.recv_timeout(std::time::Duration::from_millis(1500)) {
                    Ok(ips) => {
                        session.append_log(&format!(
                            "[分流] 布线期间并行解析到 {} 个内网地址，第 0 轮不用再等一次解析",
                            ips.len()
                        ));
                        for ip in ips {
                            if !seed.contains(&ip) {
                                seed.push(ip);
                            }
                        }
                        self.resolved_early = true;
                    }
                    Err(_) => session.append_log(
                        "[分流] 并行解析没在 1500 毫秒内回来，第 0 轮照常再解析一次",
                    ),
                }
            }
            return seed;
        }
        match scan_cache_then_flush(&self.rules, &self.server_ips, &self.dynamic, &self.memo, session)
        {
            Ok(ips) => ips,
            Err(e) => {
                session.append_log(&format!("[分流] 扫描系统 DNS 缓存失败：{}", e));
                flush_dns_cache();
                Vec::new()
            }
        }
    }

    /// 起后台解析线程（Windows，回退路径）。
    ///
    /// NRPT 把查询交给系统 DNS Client，用户态看不到应答，所以拿不到「应用刚解析了
    /// 哪个地址」这个时机。这里用两条腿补：
    /// - 每 [`CACHE_POLL_INTERVAL`] 扫一遍系统 DNS 缓存，把应用刚解析过的**任意子域**
    ///   （只要属于规则里的域名）补成 `/32` 路由 —— `DOMAIN-SUFFIX` 因此不再要求
    ///   用户逐条写完整域名；
    /// - 每 [`RESOLVE_INTERVAL`] 直接向 VPN DNS 主动解析规则里的字面域名，覆盖
    ///   「还没人访问过」和「服务端轮询地址」两种情况。
    pub(super) fn start_resolve_thread(
        &mut self,
        session: &VpnSession,
        seed: Vec<Ipv4Addr>,
    ) -> Result<(), String> {
        let domains = self.tunnel_domains();
        let rules = self.rules.clone();
        let server_ips = self.server_ips.clone();
        let memo = Arc::clone(&self.memo);
        let upstreams: Vec<SocketAddrV4> = self
            .vpn_dns
            .iter()
            .map(|ip| SocketAddrV4::new(*ip, 53))
            .collect();
        let tun_dev = self.tun_dev.clone();
        let tun_index = self.tun_index();
        let dynamic = Arc::clone(&self.dynamic);
        let stop = Arc::clone(&self.stop);
        let ready = Arc::clone(&self.ready);
        let usable = Arc::clone(&self.usable);
        let log = session.clone();
        let resolved_early = self.resolved_early;
        let handle = std::thread::Builder::new()
            .name("ws-dns-resolver".to_string())
            .spawn(move || {
                resolve_loop(
                    domains,
                    rules,
                    server_ips,
                    memo,
                    upstreams,
                    tun_dev,
                    tun_index,
                    dynamic,
                    stop,
                    ready,
                    usable,
                    seed,
                    resolved_early,
                    log,
                )
            })
            .map_err(|e| format!("启动按域名解析线程失败：{}", e))?;
        self.thread = Some(handle);
        Ok(())
    }
    /// 找出「连的是规则内网地址、却不是从隧道发出的」连接并生成日志行。
    ///
    /// 为什么需要：路由注入只能影响**新连接**的选路。已经在跑的连接（典型是
    /// nginx / 数据库客户端这种长连接代理）会一直走原来的物理网卡，表现就是
    /// 「走 nginx 代理出去的请求不受规则限制」——用户在界面上看不到任何异常，
    /// 只有日志能说清「不是规则没生效，是这条连接早于规则建立」。
    ///
    /// 判定依据：远端落在我们的隧道路由里（`/32` 与 IP 规则网段），而本地地址
    /// 不是隧道网卡上的地址。反过来「从隧道发出」的连接直接跳过。
    pub(super) fn report_bypassing_connections(&mut self) -> Vec<String> {
        let routed = self.routed_cidrs();
        if routed.is_empty() {
            return Vec::new();
        }

        let script = format!(
            "$ErrorActionPreference='SilentlyContinue'; \
             $tun=@(Get-NetIPAddress -InterfaceIndex {} -AddressFamily IPv4 | \
               ForEach-Object {{ $_.IPAddress }}); \
             $conns=@(Get-NetTCPConnection -State Established | \
               Where-Object {{ $_.RemoteAddress -match '^\\d+\\.\\d+\\.\\d+\\.\\d+$' }} | \
               ForEach-Object {{ [pscustomobject]@{{ local=$_.LocalAddress; \
                 remote=$_.RemoteAddress; pid=[int]$_.OwningProcess }} }}); \
             [pscustomobject]@{{ tun=$tun; conns=$conns }} | ConvertTo-Json -Depth 4 -Compress",
            self.tun_index
        );
        let Ok(json) = crate::winps::run_json(&script) else {
            return Vec::new();
        };
        let found = bypassing_from_value(&json, &routed);
        let fresh = fresh_bypass_connections(&found, &mut self.bypass_reported);
        if fresh.is_empty() {
            return Vec::new();
        }

        let pids: Vec<u32> = {
            let mut list: Vec<u32> = fresh.iter().map(|conn| conn.pid).collect();
            list.sort_unstable();
            list.dedup();
            list
        };
        let names = process_names(&pids);
        bypass_report_lines(&fresh, &names)
    }
}

    /// 生成「一条命令删完这批隧道路由」的脚本（纯函数，便于单测断言形态）。
///
/// 每条都先查存在再删：接口已经消失时 `Remove-NetRoute` 会以非 0 退出，
/// 而收工阶段不该因为「本来就没了」报错。
fn teardown_routes_script(cidrs: &[String], index: u32) -> String {
    let list = cidrs
        .iter()
        .map(|cidr| format!("'{}'", cidr))
        .collect::<Vec<_>>()
        .join(",");
    format!(
        "foreach ($c in @({list})) {{ \
           if (@(Get-NetRoute -DestinationPrefix $c -InterfaceIndex {index} \
             -PolicyStore ActiveStore -ErrorAction SilentlyContinue).Count -gt 0) {{ \
             Remove-NetRoute -DestinationPrefix $c -InterfaceIndex {index} -Confirm:$false \
               -PolicyStore ActiveStore -ErrorAction SilentlyContinue | Out-Null }} }}",
        list = list,
        index = index
    )
}

    /// 段路由还没进内核？逐条补齐（幂等）。
    ///
    /// 判定「已存在」用的是同一张 `GetIpForwardTable2` 表：一次读表 + 若干次写，
    /// 不再为每条网段起一次 `Get-NetRoute` / `New-NetRoute`（实机整批 2 秒）。
    fn ensure_onlink_routes_native(
        cidrs: &[String],
        index: u32,
        metric: u32,
    ) -> Result<(), String> {
        if index == 0 {
            return Err("隧道接口索引为 0，无法下发路由".to_string());
        }
        let mut wanted: Vec<(Ipv4Addr, u8)> = Vec::with_capacity(cidrs.len());
        for cidr in cidrs {
            wanted.push(parse_cidr(cidr)?);
        }
        let existing = existing_routes()?;
        let mut errors: Vec<String> = Vec::new();
        for (addr, prefix_len) in &wanted {
            let already = existing.iter().any(|(if_index, seen, len)| {
                *if_index == index && seen == addr && *len == *prefix_len
            });
            if already {
                continue;
            }
            if let Err(e) = create_onlink_route(index, *addr, *prefix_len, metric) {
                errors.push(format!("{}/{}: {}", addr, prefix_len, e));
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join("; "))
        }
    }

    /// `a.b.c.d/len` → (地址, 前缀长度)，顺手把主机位抹掉。
    fn parse_cidr(cidr: &str) -> Result<(Ipv4Addr, u8), String> {
        let text = cidr.trim();
        let (addr, len) = text
            .split_once('/')
            .ok_or_else(|| format!("网段格式不对：{}", text))?;
        let addr: Ipv4Addr = addr
            .parse()
            .map_err(|_| format!("网段地址不合法：{}", text))?;
        let len: u8 = len
            .parse()
            .map_err(|_| format!("前缀长度不合法：{}", text))?;
        if len > 32 {
            return Err(format!("前缀长度不合法：{}", text));
        }
        let mask = if len == 0 { 0 } else { u32::MAX << (32 - len) };
        Ok((Ipv4Addr::from(u32::from(addr) & mask), len))
    }

    /// 读一次路由表，返回 (接口索引, 目的地址, 前缀长度)。
    fn existing_routes() -> Result<Vec<(u32, Ipv4Addr, u8)>, String> {
        let mut table: *mut MIB_IPFORWARD_TABLE2 = std::ptr::null_mut();
        let rc = unsafe { GetIpForwardTable2(AF_INET, &mut table) };
        if rc != ERROR_SUCCESS || table.is_null() {
            return Err(format!("读取路由表失败：{:?}", rc));
        }
        let mut out = Vec::new();
        let rows = unsafe { &*table };
        for i in 0..rows.NumEntries as usize {
            let row = unsafe { &*rows.Table.as_ptr().add(i) };
            if let Some(addr) = sockaddr_v4(&row.DestinationPrefix.Prefix) {
                out.push((row.InterfaceIndex, addr, row.DestinationPrefix.PrefixLength));
            }
        }
        unsafe { FreeMibTable(table as *const c_void) };
        Ok(out)
    }

    /// 建一条指向隧道网卡的 on-link 路由（下一跳 0.0.0.0，只写 ActiveStore）。
    ///
    /// TODO(platform-verify:windows): 写路由要管理员权限，本机普通权限的 shell 跑不了这条
    /// 路径；验证步骤：装 beta 包连一次 VPN，看 worker.log 有没有「[分流] IP 规则 … → 隧道」
    /// 且**没有**「原生下发 … 失败」那行，再看 `Get-NetRoute -InterfaceIndex <隧道索引>`；
    /// 期望：布线从 2 秒降到毫秒级、路由逐条正确、断开后隧道网卡上的路由清空。
    fn create_onlink_route(
        index: u32,
        addr: Ipv4Addr,
        prefix_len: u8,
        metric: u32,
    ) -> Result<(), String> {
        let mut row = MIB_IPFORWARD_ROW2::default();
        unsafe { InitializeIpForwardEntry(&mut row) };
        row.InterfaceIndex = index;
        row.DestinationPrefix.Prefix = sockaddr_inet(addr);
        row.DestinationPrefix.PrefixLength = prefix_len;
        row.NextHop = sockaddr_inet(Ipv4Addr::UNSPECIFIED);
        row.Metric = metric;
        // Protocol / 生命周期都交给 InitializeIpForwardEntry（默认 NETMGMT + 永不过期）
        let rc = unsafe { CreateIpForwardEntry2(&row) };
        // 重连 / 并发时可能已经存在：不算失败
        if rc == ERROR_SUCCESS || rc == ERROR_OBJECT_ALREADY_EXISTS {
            Ok(())
        } else {
            Err(format!("{:?}", rc))
        }
    }

    /// `SOCKADDR_INET` → IPv4；不是 IPv4 返回 `None`。
    fn sockaddr_v4(addr: &SOCKADDR_INET) -> Option<Ipv4Addr> {
        if unsafe { addr.si_family } != AF_INET {
            return None;
        }
        let bytes = unsafe { addr.Ipv4.sin_addr.S_un.S_addr }.to_ne_bytes();
        Some(Ipv4Addr::new(bytes[0], bytes[1], bytes[2], bytes[3]))
    }

    /// IPv4 → `SOCKADDR_INET`（`S_addr` 按网络字节序存，取内存顺序）。
    fn sockaddr_inet(addr: Ipv4Addr) -> SOCKADDR_INET {
        SOCKADDR_INET {
            Ipv4: SOCKADDR_IN {
                sin_family: AF_INET,
                sin_port: 0,
                sin_addr: IN_ADDR {
                    S_un: IN_ADDR_0 {
                        S_addr: u32::from_ne_bytes(addr.octets()),
                    },
                },
                sin_zero: [0; 8],
            },
        }
    }

#[cfg(test)]
mod tests {
    use super::*;
    // ---- 原生路由下发（Win32）----

    /// 手写的 `DNS_RECORD` 必须和系统结构对齐：`Data` 在 x64 上固定在第 32 字节。
    /// 这里写错不会编译失败，只会读到垃圾地址（把用户流量导到不存在的内网 IP）。
    #[test]
    fn dns_record_layout_matches_the_system_struct() {
        assert_eq!(std::mem::size_of::<DnsRecordData>(), 4);
        assert_eq!(std::mem::offset_of!(DnsRecord, wtype), 16);
        assert_eq!(std::mem::offset_of!(DnsRecord, data), 32);
    }

    /// 只查本地缓存：不发查询，所以随便一个不存在的名字也必须立刻返回 `None`。
    #[test]
    fn cache_lookup_never_hits_the_network() {
        let started = std::time::Instant::now();
        assert_eq!(dns_cache_lookup("ws-workbench-never-cached.invalid"), None);
        assert!(
            started.elapsed() < std::time::Duration::from_millis(500),
            "只查缓存不该慢：{:?}",
            started.elapsed()
        );
    }

    #[test]
    #[ignore]
    fn cache_lookup_reads_a_name_resolved_by_the_system() {
        use std::net::ToSocketAddrs;
        let name = "example.com";
        let resolved: Vec<std::net::IpAddr> = (name, 80)
            .to_socket_addrs()
            .map(|iter| iter.map(|addr| addr.ip()).collect())
            .unwrap_or_default();
        assert!(!resolved.is_empty(), "系统解析 {} 失败，先确认这台机器能上网", name);
        let cached = dns_cache_lookup(name).expect("刚解析过的名字应该还在系统缓存里");
        assert!(
            resolved.contains(&std::net::IpAddr::V4(cached)),
            "缓存里是 {}，系统解析是 {:?}",
            cached,
            resolved
        );
    }

    #[test]
    fn cidr_parsing_masks_host_bits() {
        assert_eq!(
            parse_cidr("192.168.136.0/22").unwrap(),
            (Ipv4Addr::new(192, 168, 136, 0), 22)
        );
        // 主机位不为 0 也要抹掉：内核只认网络地址
        assert_eq!(
            parse_cidr(" 10.1.2.3/24 ").unwrap(),
            (Ipv4Addr::new(10, 1, 2, 0), 24)
        );
        assert_eq!(parse_cidr("0.0.0.0/0").unwrap().1, 0);
        assert!(parse_cidr("10.0.0.0/33").is_err(), "前缀超范围要拒绝");
        assert!(parse_cidr("10.0.0.0").is_err(), "缺前缀长度要拒绝");
        assert!(parse_cidr("10.0.0.300/24").is_err(), "非法地址要拒绝");
    }

    #[test]
    fn sockaddr_round_trip_keeps_bytes_in_order() {
        let addr = Ipv4Addr::new(223, 5, 5, 5);
        let sockaddr = sockaddr_inet(addr);
        assert_eq!(unsafe { sockaddr.si_family }, AF_INET);
        assert_eq!(sockaddr_v4(&sockaddr), Some(addr));
    }

    /// 读路由表不需要管理员权限，任何一台 Windows 上都应该成功。
    #[test]
    fn routing_table_is_readable() {
        let rows = existing_routes().expect("读路由表不应该失败");
        println!("路由表 {} 条", rows.len());
        assert!(!rows.is_empty(), "真实的 Windows 上至少有几条路由");
    }



    /// 只要收到应答就算通，哪怕答案是 NXDOMAIN：这条探测问的是「隧道通不通」，
    /// 不是「这个域名有没有 A 记录」。
    #[test]
    fn dns_probe_counts_any_answer_even_nxdomain() {
        use std::net::{IpAddr, SocketAddrV4, UdpSocket};

        let upstream = UdpSocket::bind("127.0.0.1:0").expect("绑定假上游");
        let addr = upstream.local_addr().expect("上游地址");
        let worker = std::thread::spawn(move || {
            let mut buf = [0u8; 512];
            let (len, from) = upstream.recv_from(&mut buf).expect("上游应收到查询");
            let mut resp = buf[..len].to_vec();
            resp[2] |= 0x80;
            resp[3] = (resp[3] & 0xf0) | 0x03;
            resp[6..12].fill(0);
            let _ = upstream.send_to(&resp, from);
        });
        let IpAddr::V4(ip) = addr.ip() else {
            panic!("假上游应在 IPv4 上");
        };
        assert!(dns_answers(
            "nope.example.com",
            &[SocketAddrV4::new(ip, addr.port())],
            Duration::from_millis(500)
        ));
        worker.join().expect("假上游线程");
    }

    /// 一个应答都收不到就是不通，别把「没应答」当成通（否则通知又变回提前弹）。
    #[test]
    fn dns_probe_reports_no_answer() {
        use std::net::{IpAddr, SocketAddrV4, UdpSocket};

        let silent = UdpSocket::bind("127.0.0.1:0").expect("绑定不说话的端口");
        let addr = silent.local_addr().expect("上游地址");
        let IpAddr::V4(ip) = addr.ip() else {
            panic!("应在 IPv4 上");
        };
        assert!(!dns_answers(
            "nope.example.com",
            &[SocketAddrV4::new(ip, addr.port())],
            Duration::from_millis(150)
        ));
    }

    /// 扫描和清空必须在同一次 PowerShell 里、且扫描在前：顺序反了首批 /32 就没了。
    #[test]
    fn cache_scan_and_flush_share_one_process_in_the_right_order() {
        let script = build_dns_cache_and_flush_script();
        let scan = script.find("Get-DnsClientCache").expect("脚本里应有扫描");
        let flush = script.find("Clear-DnsClientCache").expect("脚本里应有清空");
        assert!(scan < flush, "先扫描再清空");
        assert_eq!(script.matches("ConvertTo-Json").count(), 1);
    }

    /// 内网端口没监听、回了 RST，也算「隧道通了」——这是省掉 6 秒白等的那条。
    #[test]
    fn refused_connection_proves_the_tunnel_is_up() {
        let refused = Err(std::io::Error::from(std::io::ErrorKind::ConnectionRefused));
        assert_eq!(classify_probe(&refused), ProbeOutcome::Rejected);
    }

    /// 超时证明不了什么：可能是端口被丢包，也可能是隧道真不通。
    #[test]
    fn timeout_is_not_evidence() {
        let timeout = Err(std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            "connect timed out",
        ));
        assert_eq!(classify_probe(&timeout), ProbeOutcome::NoAnswer);
    }

    #[test]
    fn accepted_connection_is_evidence() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");
        let stream = std::net::TcpStream::connect(addr).expect("connect");
        assert_eq!(classify_probe(&Ok(stream)), ProbeOutcome::Connected);
    }

    #[test]
    fn teardown_deletes_every_tunnel_route_in_one_process() {
        let cidrs = vec![
            "192.168.6.185/32".to_string(),
            "192.168.18.41/32".to_string(),
            "223.5.5.5/32".to_string(),
            "10.0.0.0/8".to_string(),
        ];
        let script = teardown_routes_script(&cidrs, 8);
        for cidr in &cidrs {
            assert!(
                script.contains(&format!("'{}'", cidr)),
                "{} 没进删除列表",
                cidr
            );
        }
        // 只删隧道网卡上的，别把物理网卡上同前缀的路由一起删了
        assert_eq!(script.matches("-InterfaceIndex 8").count(), 2);
        // 一条脚本一次进程：循环写在外层，不是每个网段拼一条命令
        assert_eq!(script.matches("foreach ($c in @(").count(), 1);
        assert_eq!(script.matches("Remove-NetRoute").count(), 1);
    }
}
