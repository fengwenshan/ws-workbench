//! Windows：把当前网络状态拍成一段文本（排障用）
//!
//! 全部走 PowerShell 的结构化 cmdlet 再 `Format-*` 成表，不解析 `netsh` / `route print`
//! 的本地化文本（中文系统上会变）。
//!
//! 一次调用要几百毫秒到几秒，**不要在连接主循环里同步调用**。

use crate::winps;

/// 采集入口：`if_index` 非 0 时只看隧道网卡，为 0 时拍全局。
pub fn collect(if_index: u32) -> Result<String, String> {
    winps::run(&build_script(if_index))
}

/// 生成诊断脚本（纯函数，方便单测断言「全局 / 单网卡」两种形态）。
pub fn build_script(if_index: u32) -> String {
    let iface = if if_index == 0 {
        r#"'--- adapters ---';
Get-NetAdapter | Format-Table Name,InterfaceDescription,Status,LinkSpeed,ifIndex -AutoSize | Out-String -Width 220;
'--- ipv4 ---';
Get-NetIPAddress -AddressFamily IPv4 | Format-Table IPAddress,PrefixLength,InterfaceIndex,InterfaceAlias -AutoSize | Out-String -Width 220;
'--- routes ---';
Get-NetRoute -AddressFamily IPv4 | Format-Table DestinationPrefix,NextHop,InterfaceIndex,RouteMetric -AutoSize | Out-String -Width 220;
'--- dns ---';
Get-DnsClientServerAddress | Format-Table InterfaceIndex,InterfaceAlias,AddressFamily,ServerAddresses -AutoSize | Out-String -Width 220;
"#
        .to_string()
    } else {
        format!(
            r#"'--- adapter ---';
Get-NetAdapter -InterfaceIndex {idx} | Format-List Name,InterfaceDescription,Status,LinkSpeed;
'--- ipv4 ---';
Get-NetIPAddress -InterfaceIndex {idx} -AddressFamily IPv4 | Format-List IPAddress,PrefixLength,PrefixOrigin;
'--- routes ---';
Get-NetRoute -InterfaceIndex {idx} -AddressFamily IPv4 | Format-Table DestinationPrefix,NextHop,RouteMetric -AutoSize | Out-String -Width 220;
'--- dns ---';
Get-DnsClientServerAddress -InterfaceIndex {idx} -AddressFamily IPv4 | Format-List ServerAddresses;
"#,
            idx = if_index
        )
    };
    format!(
        r#"$ErrorActionPreference='SilentlyContinue';
{iface}'--- nrpt ---';
Get-DnsClientNrptRule | Where-Object -Property DisplayName -Like 'ws-workbench:*' | Format-List DisplayName,Namespace,NameServers;
'--- dnscache ---';
Get-Service -Name Dnscache | Format-List Status,StartType
"#,
        iface = iface
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn global_dump_lists_every_adapter() {
        let script = build_script(0);
        assert!(script.contains("'--- adapters ---'"));
        // 没有接口索引时不能拼出 `-InterfaceIndex 0` 这种只看一块网卡的查询
        assert!(!script.contains("-InterfaceIndex 0 "));
    }

    #[test]
    fn tunnel_dump_is_scoped_to_the_interface() {
        let script = build_script(34);
        assert!(script.contains("-InterfaceIndex 34"));
        assert!(script.contains("'--- nrpt ---'"));
        assert!(script.contains("'--- dnscache ---'"));
    }
}
