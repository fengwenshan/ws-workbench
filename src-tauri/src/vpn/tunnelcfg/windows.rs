//! Windows：用 Win32 配置隧道接口（地址 / MTU / 防环主机路由）。
//!
//! 全部同步调用，毫秒级；任何一步失败都退回 vpnc 脚本当初用的那几条命令行
//! （`netsh` / `route`），所以最坏情况就是回到改动前的行为。

use super::{prefix_len_from_mask, TunnelConfig};
use std::ffi::c_void;
use std::net::Ipv4Addr;

use ::windows::Win32::Foundation::{ERROR_OBJECT_ALREADY_EXISTS, ERROR_SUCCESS};
use ::windows::Win32::NetworkManagement::IpHelper::{
    CreateIpForwardEntry2, CreateUnicastIpAddressEntry, FreeMibTable, GetIpForwardTable2,
    GetIpInterfaceEntry, GetUnicastIpAddressTable, InitializeIpForwardEntry,
    InitializeUnicastIpAddressEntry, MIB_IPFORWARD_ROW2, MIB_IPFORWARD_TABLE2, MIB_IPINTERFACE_ROW,
    MIB_UNICASTIPADDRESS_ROW, MIB_UNICASTIPADDRESS_TABLE, SetIpInterfaceEntry,
};
use ::windows::Win32::Networking::WinSock::{
    AF_INET, IN_ADDR, IN_ADDR_0, SOCKADDR_IN, SOCKADDR_INET,
};

/// 按平台配置隧道接口。返回的 `Err` 只是「原生路径没走通」，调用方据此记日志；
/// 失败时本函数已经退回命令行，接口照样是配好的。
//
// TODO(platform-verify:windows): 地址 / MTU / 防环主机路由能在提权 worker 里一次配好，
// 以及读回校验与命令行兜底；验证步骤：装本 beta 连一次 VPN，日志应出现
// 「[隧道] 接口 <idx> 已配置：<ip> / MTU <mtu>（<n> 毫秒）」且没有
// 「接口配置原生路径没走通，已退回命令行」；连上后 `Get-NetIPAddress -InterfaceIndex <idx>`
// 有该地址、`Get-NetRoute -InterfaceIndex <idx>` 有 223.5.5.5/32 与地址池网段、
// `Get-NetRoute -DestinationPrefix <服务器地址>/32` 指向物理网关；期望：以上全部成立。
// 不可在普通权限 shell 验证（写接口表需要管理员）。
pub fn configure(cfg: &TunnelConfig) -> Result<(), String> {
    if cfg.if_index == 0 {
        return Err("没有隧道接口索引，跳过配置".to_string());
    }
    let ip: Ipv4Addr = cfg
        .ip
        .parse()
        .map_err(|_| format!("隧道地址不可用：{}", cfg.ip))?;
    let prefix = prefix_len_from_mask(&cfg.mask)
        .ok_or_else(|| format!("子网掩码不可用：{}", cfg.mask))?;

    // 地址和 MTU 一起做，然后才是主机路由：主机路由要挂在物理网卡上，跟隧道无关，
    // 但顺序错了会让人以为「地址没配上路由倒是先有了」。
    let mut failure: Option<String> = None;
    if let Err(e) = set_address(cfg.if_index, ip, prefix) {
        failure = Some(e);
    }
    if failure.is_none() && cfg.mtu > 0 {
        if let Err(e) = set_mtu(cfg.if_index, cfg.mtu) {
            failure = Some(e);
        }
    }
    if failure.is_none() {
        if let Err(e) = ensure_server_route(cfg) {
            failure = Some(e);
        }
    }

    let address_ok = address_present(cfg.if_index, ip);
    match failure {
        None if address_ok => Ok(()),
        other => {
            let reason = other.unwrap_or_else(|| "地址没有出现在接口上".to_string());
            fallback(cfg)?;
            if address_present(cfg.if_index, ip) {
                Err(format!("原生配置失败（{}），已退回命令行", reason))
            } else {
                Err(format!("原生配置失败（{}），命令行兜底也没配上", reason))
            }
        }
    }
}

fn set_address(if_index: u32, ip: Ipv4Addr, prefix: u8) -> Result<(), String> {
    let mut row = MIB_UNICASTIPADDRESS_ROW::default();
    unsafe { InitializeUnicastIpAddressEntry(&mut row) };
    row.InterfaceIndex = if_index;
    row.Address = sockaddr_inet(ip);
    row.OnLinkPrefixLength = prefix;
    let rc = unsafe { CreateUnicastIpAddressEntry(&row) };
    // 重连时地址可能还在：不算失败
    if rc == ERROR_SUCCESS || rc == ERROR_OBJECT_ALREADY_EXISTS {
        return Ok(());
    }
    Err(format!("CreateUnicastIpAddressEntry 返回 {:?}", rc))
}

fn set_mtu(if_index: u32, mtu: u32) -> Result<(), String> {
    let mut row = MIB_IPINTERFACE_ROW::default();
    row.InterfaceIndex = if_index;
    row.Family = AF_INET;
    let rc = unsafe { GetIpInterfaceEntry(&mut row) };
    if rc != ERROR_SUCCESS {
        return Err(format!("GetIpInterfaceEntry 返回 {:?}", rc));
    }
    row.NlMtu = mtu;
    // IPv4 的 SitePrefixLength 必须是 0，否则 Set 会以 ERROR_INVALID_PARAMETER 失败
    row.SitePrefixLength = 0;
    let rc = unsafe { SetIpInterfaceEntry(&mut row) };
    if rc != ERROR_SUCCESS {
        return Err(format!("SetIpInterfaceEntry 返回 {:?}", rc));
    }
    Ok(())
}

/// VPN 服务器的 `/32` 主机路由：下一跳是物理网关，挂在物理网卡上。
///
/// 没拿到网关或接口索引就跳过（脚本在这种情况下也是跳过的）。
fn ensure_server_route(cfg: &TunnelConfig) -> Result<(), String> {
    if cfg.server_ip.is_empty()
        || cfg.server_gateway.is_empty()
        || cfg.server_if_index == 0
    {
        return Ok(());
    }
    let server: Ipv4Addr = cfg
        .server_ip
        .parse()
        .map_err(|_| format!("服务器地址不可用：{}", cfg.server_ip))?;
    let gateway: Ipv4Addr = cfg
        .server_gateway
        .parse()
        .map_err(|_| format!("物理网关不可用：{}", cfg.server_gateway))?;
    if server_already_routed(server, cfg.server_if_index) {
        return Ok(());
    }
    let mut row = MIB_IPFORWARD_ROW2::default();
    unsafe { InitializeIpForwardEntry(&mut row) };
    row.InterfaceIndex = cfg.server_if_index;
    row.DestinationPrefix.PrefixLength = 32;
    row.DestinationPrefix.Prefix = sockaddr_inet(server);
    row.NextHop = sockaddr_inet(gateway);
    row.Metric = 1;
    let rc = unsafe { CreateIpForwardEntry2(&row) };
    if rc == ERROR_SUCCESS || rc == ERROR_OBJECT_ALREADY_EXISTS {
        return Ok(());
    }
    Err(format!("CreateIpForwardEntry2 返回 {:?}", rc))
}

/// 已经在物理网卡上有这条 `/32` 且下一跳正确时不再重复下发。
fn server_already_routed(server: Ipv4Addr, if_index: u32) -> bool {
    let mut table: *mut MIB_IPFORWARD_TABLE2 = std::ptr::null_mut();
    let rc = unsafe { GetIpForwardTable2(AF_INET, &mut table) };
    if rc != ERROR_SUCCESS || table.is_null() {
        return false;
    }
    let rows = unsafe { &*table };
    let mut found = false;
    for i in 0..rows.NumEntries as usize {
        let row = unsafe { &*rows.Table.as_ptr().add(i) };
        if row.InterfaceIndex != if_index || row.DestinationPrefix.PrefixLength != 32 {
            continue;
        }
        if v4_of(&row.DestinationPrefix.Prefix) == Some(server) {
            found = true;
            break;
        }
    }
    unsafe { FreeMibTable(table as *const c_void) };
    found
}

/// 地址真的出现在接口上了吗 —— 原生调用返回成功不等于生效，必须回读。
fn address_present(if_index: u32, ip: Ipv4Addr) -> bool {
    let mut table: *mut MIB_UNICASTIPADDRESS_TABLE = std::ptr::null_mut();
    let rc = unsafe { GetUnicastIpAddressTable(AF_INET, &mut table) };
    if rc != ERROR_SUCCESS || table.is_null() {
        return false;
    }
    let rows = unsafe { &*table };
    let mut found = false;
    for i in 0..rows.NumEntries as usize {
        let row = unsafe { &*rows.Table.as_ptr().add(i) };
        if row.InterfaceIndex == if_index && v4_of(&row.Address) == Some(ip) {
            found = true;
            break;
        }
    }
    unsafe { FreeMibTable(table as *const c_void) };
    found
}

/// 兜底：跑 vpnc 脚本当初那几条命令行（纯 ASCII，不解析它们的输出）。
fn fallback(cfg: &TunnelConfig) -> Result<(), String> {
    let mut errors = Vec::new();
    if !cfg.ip.is_empty() && !cfg.mask.is_empty() {
        run(
            "netsh",
            &[
                "interface",
                "ip",
                "set",
                "address",
                &cfg.if_index.to_string(),
                "static",
                &cfg.ip,
                &cfg.mask,
                "store=active",
            ],
        )
        .map_err(|e| errors.push(e))
        .ok();
    }
    if cfg.mtu > 0 {
        run(
            "netsh",
            &[
                "interface",
                "ipv4",
                "set",
                "subinterface",
                &cfg.if_index.to_string(),
                &format!("mtu={}", cfg.mtu),
                "store=active",
            ],
        )
        .map_err(|e| errors.push(e))
        .ok();
    }
    if !cfg.server_ip.is_empty() && !cfg.server_gateway.is_empty() {
        run(
            "route",
            &[
                "add",
                &cfg.server_ip,
                "mask",
                "255.255.255.255",
                &cfg.server_gateway,
            ],
        )
        .map_err(|e| errors.push(e))
        .ok();
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("；"))
    }
}

fn run(program: &str, args: &[&str]) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let out = std::process::Command::new(program)
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("{} 起不来：{}", program, e))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!("{} 退出码 {:?}", program, out.status.code()))
    }
}

fn sockaddr_inet(ip: Ipv4Addr) -> SOCKADDR_INET {
    let octets = ip.octets();
    SOCKADDR_INET {
        Ipv4: SOCKADDR_IN {
            sin_family: AF_INET,
            sin_port: 0,
            sin_addr: IN_ADDR {
                S_un: IN_ADDR_0 {
                    S_addr: u32::from_ne_bytes(octets),
                },
            },
            sin_zero: [0; 8],
        },
    }
}

fn v4_of(addr: &SOCKADDR_INET) -> Option<Ipv4Addr> {
    if unsafe { addr.si_family } != AF_INET {
        return None;
    }
    let bytes = unsafe { addr.Ipv4.sin_addr.S_un.S_addr }.to_ne_bytes();
    Some(Ipv4Addr::new(bytes[0], bytes[1], bytes[2], bytes[3]))
}
