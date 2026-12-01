//! Windows：一个 PowerShell 取回三张表。
//!
//! `Get-NetIPAddress` / `Get-NetRoute` / `Get-NetIPInterface` 每条都要 1 秒以上，
//! 再加上三次进程启动，分开取是 4.6 秒。这里拼成一个脚本：先用 `Get-NetAdapter`
//! 建一张 ifIndex → 驱动描述的表（后两条 cmdlet 自己不带描述），再依次查询，
//! 最后输出一个 JSON 对象。
//!
//! 输出形态和 `route.rs` 里三个单独入口完全一致，字段名直接复用它的 serde 契约。

use super::super::route::{DefaultRoute, InterfaceInfo, InterfaceMetric};
use crate::winps;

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

/// 跑一次脚本并解析成三张表。取不到的表返回空（与单表入口的 `unwrap_or_default` 一致）。
pub fn capture() -> (Vec<InterfaceInfo>, Vec<DefaultRoute>, Vec<InterfaceMetric>) {
    let text = match winps::run(&build_script()) {
        Ok(text) => text,
        Err(_) => return (Vec::new(), Vec::new(), Vec::new()),
    };
    parse(&text)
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
}
