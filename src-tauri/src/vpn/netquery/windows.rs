//! Windows：本地网络快照（网卡 / 默认路由 / 接口跃点）。
//!
//! 以前是一个 PowerShell 脚本取回三张表：`Get-NetAdapter` 建描述表，
//! 再 `Get-NetIPAddress` / `Get-NetRoute` / `Get-NetIPInterface` 各查一遍。
//! 拼成一个脚本之后已经省掉两次进程启动，但实机（12-02 09:24）仍然要 2.9 秒，
//! 全压在「点连接到能用」的路上。
//!
//! 这三张表本来就是 Win32 的结构化数据，PowerShell 只是转了一道手：
//!
//! - `GetAdaptersAddresses`：网卡（ifIndex / 别名 / 驱动描述）+ 它的 IPv4 地址与前缀长度；
//! - `GetIpForwardTable2`：路由表，筛出 `PrefixLength == 0` 就是默认路由；
//! - `GetIpInterfaceTable`：每个接口的跃点数。
//!
//! 三个调用都是毫秒级，而且**不需要管理员权限**（只读系统表）。
//!
//! PowerShell 那条路保留成兜底：Win32 调用整体失败（老系统、接口异常、返回空）时
//! 行为与以前完全一致，不会因为换了实现就「拿不到快照」。

use super::super::route::{DefaultRoute, InterfaceInfo, InterfaceMetric};
use crate::winps;

/// 采集三张表。优先走 Win32，取不到网卡列表就退回 PowerShell 脚本。
pub fn capture() -> (Vec<InterfaceInfo>, Vec<DefaultRoute>, Vec<InterfaceMetric>) {
    let native = native::capture();
    if native.0.is_empty() {
        return capture_by_script();
    }
    native
}

/// PowerShell 兜底：一个脚本取回三张表。
fn capture_by_script() -> (Vec<InterfaceInfo>, Vec<DefaultRoute>, Vec<InterfaceMetric>) {
    match winps::run(&build_script()) {
        Ok(text) => parse(&text),
        Err(_) => (Vec::new(), Vec::new(), Vec::new()),
    }
}

/// 生成采集脚本（纯函数，方便单测断言「一次进程问完三件事」）。
pub fn build_script() -> String {
    // `-Depth 6`：默认深度 2 会把嵌套的对象数组压成字符串
    "$ErrorActionPreference='SilentlyContinue'; \
     $desc=@{}; Get-NetAdapter | ForEach-Object { $desc[[int]$_.ifIndex] = $_.InterfaceDescription }; \
     ConvertTo-Json -InputObject ([pscustomobject]@{ \
       ip = @(Get-NetIPAddress -AddressFamily IPv4 | ForEach-Object { \
         [pscustomobject]@{ IPAddress=$_.IPAddress; PrefixLength=$_.PrefixLength; \
           InterfaceIndex=$_.InterfaceIndex; InterfaceAlias=$_.InterfaceAlias; \
           InterfaceDescription=$desc[[int]$_.InterfaceIndex] } }); \
       default = @(Get-NetRoute -DestinationPrefix '0.0.0.0/0' -PolicyStore ActiveStore | \
         ForEach-Object { [pscustomobject]@{ NextHop=$_.NextHop; \
           InterfaceIndex=$_.InterfaceIndex; InterfaceAlias=$_.InterfaceAlias; \
           RouteMetric=$_.RouteMetric; \
           InterfaceDescription=$desc[[int]$_.InterfaceIndex] } }); \
       metrics = @(Get-NetIPInterface -AddressFamily IPv4 | \
         Select-Object InterfaceIndex,InterfaceMetric) }) -Depth 6 -Compress"
        .to_string()
}

/// 把脚本输出解析成三张表（纯函数，单测直接用实机样本）。
pub fn parse(text: &str) -> (Vec<InterfaceInfo>, Vec<DefaultRoute>, Vec<InterfaceMetric>) {
    let text = text.trim();
    if text.is_empty() {
        return (Vec::new(), Vec::new(), Vec::new());
    }
    let value: serde_json::Value = match serde_json::from_str(text) {
        Ok(value) => value,
        Err(_) => return (Vec::new(), Vec::new(), Vec::new()),
    };
    let items = |key: &str| {
        value
            .get(key)
            .cloned()
            .map(winps::json_array)
            .unwrap_or_default()
    };
    let interfaces = items("ip")
        .into_iter()
        .filter_map(|item| serde_json::from_value::<InterfaceInfo>(item).ok())
        // 169.254.x.x 是链路本地地址，没有参考价值
        .filter(|info| !info.ip.starts_with("169.254."))
        .collect();
    let routes = items("default")
        .into_iter()
        .filter_map(|item| serde_json::from_value::<DefaultRoute>(item).ok())
        .collect();
    let metrics = items("metrics")
        .into_iter()
        .filter_map(|item| serde_json::from_value::<InterfaceMetric>(item).ok())
        .collect();
    (interfaces, routes, metrics)
}

/// Win32 实现：三次只读系统调用，毫秒级返回。
mod native {
    use super::*;
    use std::ffi::c_void;
    use std::net::Ipv4Addr;
    use windows::Win32::Foundation::{ERROR_BUFFER_OVERFLOW, ERROR_SUCCESS};
    use windows::Win32::NetworkManagement::IpHelper::{
        FreeMibTable, GetAdaptersAddresses, GetIpForwardTable2, GetIpInterfaceTable,
        GAA_FLAG_INCLUDE_PREFIX, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER,
        GAA_FLAG_SKIP_MULTICAST, IP_ADAPTER_ADDRESSES_LH, MIB_IPFORWARD_TABLE2,
        MIB_IPINTERFACE_TABLE,
    };
    use windows::Win32::Networking::WinSock::{
        AF_INET, SOCKADDR, SOCKADDR_IN, SOCKADDR_INET, SOCKET_ADDRESS,
    };

    pub(super) fn capture() -> (Vec<InterfaceInfo>, Vec<DefaultRoute>, Vec<InterfaceMetric>) {
        (interfaces(), default_routes(), interface_metrics())
    }

    /// 网卡 + IPv4 地址（一个网卡有多条地址就出多条，与 PowerShell 的形态一致）。
    fn interfaces() -> Vec<InterfaceInfo> {
        let mut out = Vec::new();
        let mut size: u32 = 16 * 1024;
        let mut buf: Vec<u64> = vec![0; size as usize / 8 + 2];
        let flags = GAA_FLAG_INCLUDE_PREFIX
            | GAA_FLAG_SKIP_ANYCAST
            | GAA_FLAG_SKIP_MULTICAST
            | GAA_FLAG_SKIP_DNS_SERVER;
        // 缓冲区不够时系统回 ERROR_BUFFER_OVERFLOW 并把需要的字节数写回 size
        for _ in 0..4 {
            let rc = unsafe {
                GetAdaptersAddresses(
                    AF_INET.0 as u32,
                    flags,
                    None,
                    Some(buf.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH),
                    &mut size,
                )
            };
            if rc == ERROR_BUFFER_OVERFLOW.0 {
                buf = vec![0; size as usize / 8 + 2];
                continue;
            }
            if rc != ERROR_SUCCESS.0 {
                return out;
            }
            let mut adapter = buf.as_ptr() as *const IP_ADAPTER_ADDRESSES_LH;
            while !adapter.is_null() {
                let item = unsafe { &*adapter };
                let index = unsafe { item.Anonymous1.Anonymous.IfIndex };
                let alias = pwstr(item.FriendlyName);
                let description = pwstr(item.Description);
                let mut unicast = item.FirstUnicastAddress;
                while !unicast.is_null() {
                    let entry = unsafe { &*unicast };
                    let Some(sockaddr) = sockaddr_of(&entry.Address) else {
                        unicast = entry.Next;
                        continue;
                    };
                    if let Some((ip, prefix_len)) = v4_of(sockaddr, entry.OnLinkPrefixLength)
                    {
                        out.push(InterfaceInfo {
                            ip,
                            prefix_len,
                            index,
                            alias: alias.clone(),
                            description: description.clone(),
                        });
                    }
                    unicast = entry.Next;
                }
                adapter = item.Next;
            }
            return out;
        }
        out
    }

    /// 默认路由（`0.0.0.0/0`），带「驱动描述」以识别 VPN 网卡。
    fn default_routes() -> Vec<DefaultRoute> {
        let mut out = Vec::new();
        let table: *mut MIB_IPFORWARD_TABLE2 = match mib_table(|ptr| unsafe {
            GetIpForwardTable2(AF_INET, ptr as *mut *mut MIB_IPFORWARD_TABLE2)
        }) {
            Some(ptr) => ptr,
            None => return out,
        };
        let names = adapter_names();
        let rows = unsafe { &*table };
        for i in 0..rows.NumEntries as usize {
            let row = unsafe { &*rows.Table.as_ptr().add(i) };
            if row.DestinationPrefix.PrefixLength != 0 {
                continue;
            }
            let index = row.InterfaceIndex;
            let (alias, description) = names
                .iter()
                .find(|(if_index, _, _)| *if_index == index)
                .map(|(_, alias, description)| (alias.clone(), description.clone()))
                .unwrap_or_default();
            out.push(DefaultRoute {
                next_hop: ip_string(&row.NextHop),
                index,
                alias,
                metric: row.Metric,
                description,
            });
        }
        unsafe { FreeMibTable(table as *const c_void) };
        out
    }

    /// 每个接口的跃点数。
    fn interface_metrics() -> Vec<InterfaceMetric> {
        let mut out = Vec::new();
        let table: *mut MIB_IPINTERFACE_TABLE = match mib_table(|ptr| unsafe {
            GetIpInterfaceTable(AF_INET, ptr as *mut *mut MIB_IPINTERFACE_TABLE)
        }) {
            Some(ptr) => ptr,
            None => return out,
        };
        let rows = unsafe { &*table };
        for i in 0..rows.NumEntries as usize {
            let row = unsafe { &*rows.Table.as_ptr().add(i) };
            out.push(InterfaceMetric {
                index: row.InterfaceIndex,
                metric: row.Metric,
            });
        }
        unsafe { FreeMibTable(table as *const c_void) };
        out
    }

    /// 调用 `GetIpForwardTable2` / `GetIpInterfaceTable` 这类「返回 MIB 表指针」的 API。
    fn mib_table<T>(call: impl Fn(*mut c_void) -> windows::Win32::Foundation::WIN32_ERROR) -> Option<*mut T> {
        let mut table: *mut T = std::ptr::null_mut();
        let rc = call(&mut table as *mut *mut T as *mut c_void);
        if rc != ERROR_SUCCESS || table.is_null() {
            return None;
        }
        Some(table)
    }

    /// ifIndex → (别名, 驱动描述)，用于给默认路由补上「是不是 VPN 网卡」。
    fn adapter_names() -> Vec<(u32, String, String)> {
        let mut out = Vec::new();
        let mut size: u32 = 16 * 1024;
        let mut buf: Vec<u64> = vec![0; size as usize / 8 + 2];
        let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
        for _ in 0..4 {
            let rc = unsafe {
                GetAdaptersAddresses(
                    AF_INET.0 as u32,
                    flags,
                    None,
                    Some(buf.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH),
                    &mut size,
                )
            };
            if rc == ERROR_BUFFER_OVERFLOW.0 {
                buf = vec![0; size as usize / 8 + 2];
                continue;
            }
            if rc != ERROR_SUCCESS.0 {
                return out;
            }
            let mut adapter = buf.as_ptr() as *const IP_ADAPTER_ADDRESSES_LH;
            while !adapter.is_null() {
                let item = unsafe { &*adapter };
                out.push((
                    unsafe { item.Anonymous1.Anonymous.IfIndex },
                    pwstr(item.FriendlyName),
                    pwstr(item.Description),
                ));
                adapter = item.Next;
            }
            return out;
        }
        out
    }

    /// `SOCKET_ADDRESS` → `SOCKADDR`：长度不够（不是 IPv4/IPv6 地址）就当没有。
    fn sockaddr_of(addr: &SOCKET_ADDRESS) -> Option<&SOCKADDR> {
        if addr.lpSockaddr.is_null()
            || (addr.iSockaddrLength as usize) < std::mem::size_of::<SOCKADDR_IN>()
        {
            return None;
        }
        Some(unsafe { &*addr.lpSockaddr })
    }

    /// `SOCKADDR` → (点分地址, 前缀长度)；不是 IPv4 就返回 `None`。
    fn v4_of(addr: &SOCKADDR, prefix_len: u8) -> Option<(String, u8)> {
        if addr.sa_family != AF_INET {
            return None;
        }
        let v4 = unsafe { *(addr as *const SOCKADDR as *const SOCKADDR_IN) };
        let ip = v4_from(v4);
        // 169.254.x.x 是链路本地地址，和 PowerShell 那条路一样丢掉
        if ip.octets()[0] == 169 && ip.octets()[1] == 254 {
            return None;
        }
        Some((ip.to_string(), prefix_len))
    }

    fn ip_string(addr: &SOCKADDR_INET) -> String {
        if unsafe { addr.si_family } == AF_INET {
            let v4 = unsafe { addr.Ipv4 };
            return v4_from(v4).to_string();
        }
        String::new()
    }

    fn v4_from(addr: SOCKADDR_IN) -> Ipv4Addr {
        // `S_addr` 是网络字节序：按内存顺序取出来就是点分顺序
        let bytes = unsafe { addr.sin_addr.S_un.S_addr }.to_ne_bytes();
        Ipv4Addr::new(bytes[0], bytes[1], bytes[2], bytes[3])
    }

    fn pwstr(ptr: windows::core::PWSTR) -> String {
        if ptr.is_null() {
            return String::new();
        }
        unsafe { ptr.to_string() }.unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_process_asks_all_three_questions() {
        let script = build_script();
        assert!(script.contains("Get-NetIPAddress"));
        assert!(script.contains("Get-NetRoute"));
        assert!(script.contains("Get-NetIPInterface"));
        // 描述表只建一次：分开取三次就是三次 Get-NetAdapter
        assert_eq!(script.matches("Get-NetAdapter").count(), 1);
        // 三个数组都要，缺一个调用方就得再起一次进程
        assert!(script.contains("ip = @("));
        assert!(script.contains("default = @("));
        assert!(script.contains("metrics = @("));
        // 默认深度会把嵌套对象压成字符串
        assert!(script.contains("-Depth 6"));
    }

    #[test]
    fn parses_three_tables_from_one_json() {
        // 实机形态：每张表都是一个数组；单元素时 PowerShell 会自动降级成对象
        let text = r#"{"ip":[{"IPAddress":"192.168.3.20","PrefixLength":24,"InterfaceIndex":5,
            "InterfaceAlias":"以太网","InterfaceDescription":"Realtek PCIe GbE Family Controller"},
            {"IPAddress":"169.254.1.1","PrefixLength":16,"InterfaceIndex":7,
            "InterfaceAlias":"以太网 2","InterfaceDescription":"x"}],
            "default":{"NextHop":"192.168.3.1","InterfaceIndex":5,"InterfaceAlias":"以太网",
            "RouteMetric":25,"InterfaceDescription":"Realtek PCIe GbE Family Controller"},
            "metrics":[{"InterfaceIndex":5,"InterfaceMetric":25},{"InterfaceIndex":8,"InterfaceMetric":1}]}"#;
        let (interfaces, routes, metrics) = parse(text);
        assert_eq!(interfaces.len(), 1, "链路本地地址要丢掉");
        assert_eq!(interfaces[0].index, 5);
        assert_eq!(routes.len(), 1, "单条默认路由会被降级成对象，也要能解析");
        assert_eq!(routes[0].next_hop, "192.168.3.1");
        assert_eq!(metrics.len(), 2);
        assert_eq!(metrics[1].index, 8);
    }

    #[test]
    fn empty_output_is_not_an_error() {
        let (i, r, m) = parse("   ");
        assert!(i.is_empty() && r.is_empty() && m.is_empty());
    }

    /// 实机对照：Win32 与 PowerShell 两条路必须拿到同样的三张表。
    /// 只在 Windows 手工跑：`cargo test --lib -- --ignored native_matches_script`
    #[test]
    #[ignore]
    fn native_matches_script() {
        let started = std::time::Instant::now();
        let (ni, nr, nm) = native::capture();
        let native_ms = started.elapsed().as_millis();
        let started = std::time::Instant::now();
        let (si, sr, sm) = capture_by_script();
        let script_ms = started.elapsed().as_millis();
        println!("native {} ms / script {} ms", native_ms, script_ms);
        println!("native ip={} default={} metrics={}", ni.len(), nr.len(), nm.len());
        println!("script ip={} default={} metrics={}", si.len(), sr.len(), sm.len());
        for i in &ni {
            println!("  ip {} {} {} {:?} {:?}", i.ip, i.prefix_len, i.index, i.alias, i.description);
        }
        for r in &nr {
            println!("  default {} idx={} metric={} alias={:?} desc={:?}", r.next_hop, r.index, r.metric, r.alias, r.description);
        }
        assert_eq!(ni.len(), si.len(), "网卡条数要一致");
        assert_eq!(nr.len(), sr.len(), "默认路由条数要一致");
        assert_eq!(nm.len(), sm.len(), "接口跃点条数要一致");
    }
}
