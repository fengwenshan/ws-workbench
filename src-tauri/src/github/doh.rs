//! DoH（DNS over HTTPS）解析：拿各 GitHub 域名当前真实的候选 IP。
//!
//! 用国内公共 DNS 的 JSON API，直接以 IP 访问（免「先解析 DoH 域名」的引导问题）：
//! - 阿里：`http://223.5.5.5/resolve?name=<domain>&type=1`
//! - 腾讯：`https://119.29.29.29/dnsquery?name=<domain>&type=1`（证书是 dns.pub，
//!   校验不可用时跳过该源，还有阿里与内置兜底可用，不开危险的不校验证书开关）
//!
//! 返回的 IP 只是「候选」，后续还要过 TLS 实测 + 内容校验（见 [`crate::github::probe`]），
//! DNS 污染返回的假 IP 过不了校验，不会进入 hosts。纯解析逻辑 [`parse_answers`]
//! 不依赖网络，可单测。

use std::net::Ipv4Addr;
use std::time::Duration;

use serde_json::Value;

use crate::updates::ensure_crypto_provider;

/// DoH 源。`url` 里的 `{name}` 是查询域名占位。
const SOURCES: &[(&str, &str)] = &[
    ("alidoh", "http://223.5.5.5/resolve?name={name}&type=1"),
    ("tencentdoh", "https://119.29.29.29/dnsquery?name={name}&type=1"),
];

/// 单次解析超时（DoH 挂了要快速落兜底，不能拖慢整体测速）。
const RESOLVE_TIMEOUT: Duration = Duration::from_secs(3);

/// 解析 DoH JSON 应答里的 A 记录。
///
/// 阿里与腾讯的应答格式不同：
/// - 阿里 `Status`（数字，0 = NOERROR），`Answer: [{name, TTL, data: "1.2.3.4"}]`
/// - 腾讯 `Status`，`data: [{name, ttl, type, data: "1.2.3.4"}]`
///
/// 两者共同点：数组元素的 `data` 字段是记录值。这里不做格式区分，`Answer`/`data`
/// 都试；只取能解析成 IPv4 的 `data`（type=1 由查询参数保证，仍再验一遍）。
pub fn parse_answers(body: &str) -> Vec<String> {
    let Ok(value) = serde_json::from_str::<Value>(body) else {
        return Vec::new();
    };
    // Status 非 0（NOERROR）视为失败，避免把 NXDOMAIN/错误应答当空结果混过去
    if value.get("Status").and_then(Value::as_u64).unwrap_or(1) != 0 {
        return Vec::new();
    }
    let mut out = Vec::new();
    // 阿里用 `Answer`，腾讯用 `data`（小写 d，整个应答只有这一个数组键）；
    // 数组元素里存记录值的字段都叫 `data`
    let records = value
        .get("Answer")
        .or_else(|| value.get("data"))
        .and_then(Value::as_array);
    let Some(records) = records else {
        return out;
    };
    for record in records {
        let data = record.get("data").and_then(Value::as_str).unwrap_or("");
        if let Ok(ip) = data.trim().parse::<Ipv4Addr>() {
            out.push(ip.to_string());
        }
    }
    out
}

/// 并发查所有 DoH 源，合并去重（保序：先返回的源排前）。
pub async fn resolve(domain: &str) -> Vec<String> {
    ensure_crypto_provider();
    let client = match reqwest::Client::builder()
        .connect_timeout(RESOLVE_TIMEOUT)
        .timeout(RESOLVE_TIMEOUT)
        .build()
    {
        Ok(client) => client,
        Err(err) => {
            eprintln!("[github-accel] 创建 DoH 客户端失败: {err}");
            return Vec::new();
        }
    };

    let mut tasks = Vec::with_capacity(SOURCES.len());
    for (name, template) in SOURCES {
        let url = template.replace("{name}", domain);
        let client = client.clone();
        let name = name.to_string();
        tasks.push(tauri::async_runtime::spawn(async move {
            match client.get(&url).send().await {
                Ok(resp) => match resp.text().await {
                    Ok(body) => (name, parse_answers(&body)),
                    Err(err) => {
                        eprintln!("[github-accel] DoH[{name}] 读应答失败: {err}");
                        (name, Vec::new())
                    }
                },
                Err(err) => {
                    eprintln!("[github-accel] DoH[{name}] 请求失败: {err}");
                    (name, Vec::new())
                }
            }
        }));
    }

    let mut merged: Vec<String> = Vec::new();
    for task in tasks {
        if let Ok((_, ips)) = task.await {
            for ip in ips {
                if !merged.contains(&ip) {
                    merged.push(ip);
                }
            }
        }
    }
    // 每域名候选截断：实测阶段每 IP 都要花时间，太多候选拖慢整体
    merged.truncate(6);
    merged
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_alidoh_answer() {
        let body = r#"{"Status":0,"TC":false,"RD":true,"RA":true,"AD":false,"CD":false,
            "Question":[{"name":"github.com","type":1}],
            "Answer":[{"name":"github.com","TTL":60,"type":1,"data":"140.82.121.4"},
                      {"name":"github.com","TTL":60,"type":1,"data":"20.27.177.113"}]}"#;
        let ips = parse_answers(body);
        assert_eq!(ips, vec!["140.82.121.4", "20.27.177.113"]);
    }

    #[test]
    fn parses_tencent_doh_answer() {
        let body = r#"{"Status":0,"data":[{"name":"api.github.com","ttl":600,"type":1,
            "data":"20.205.243.168"},{"name":"api.github.com","ttl":600,"type":5,
            "data":"github.com."}]}"#;
        let ips = parse_answers(body);
        assert_eq!(ips, vec!["20.205.243.168"]);
    }

    #[test]
    fn rejects_nxdomain_and_bad_json() {
        // Status 非 0
        assert!(parse_answers(r#"{"Status":3,"Answer":[]}"#).is_empty());
        assert!(parse_answers("不是 JSON").is_empty());
        assert!(parse_answers("").is_empty());
    }

    #[test]
    fn ignores_non_ipv4_data() {
        let body = r#"{"Status":0,"Answer":[{"name":"x","type":28,"data":"2607:f8b0:4005:80a::200e"},
            {"name":"x","type":1,"data":" 1.2.3.4 "},{"name":"x","type":1,"data":"not-an-ip"}]}"#;
        assert_eq!(parse_answers(body), vec!["1.2.3.4"]);
    }

    #[test]
    fn missing_answer_or_data_empty() {
        assert!(parse_answers(r#"{"Status":0}"#).is_empty());
    }
}
