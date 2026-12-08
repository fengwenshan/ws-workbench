//! 钉 IP 实测：对「域名 → 候选 IP」做真实 HTTPS 请求，挑出可用且最快的 IP。
//!
//! 等价 curl `--resolve <domain>:443:<ip>`：TCP 直连指定 IP，TLS SNI 与证书校验
//! 仍用真域名（reqwest 的 `resolve(domain, addr)`）。证书校验正常开启——假 IP
//! （DNS 污染）过不了证书，SNI 封锁表现为连接失败或校验失败，都算该 IP 不可用。
//!
//! 内容校验沿用 `github-hosts-pick.sh` 的思路：只看 HTTP 200 会被返回 `"OK"`
//! 字符串的假服务器骗过，必须校验响应体特征。
//!
//! 纯逻辑（[`content_ok`]、[`score_sort_key`]）不依赖网络，可单测。

use std::cmp::Reverse;
use std::net::{Ipv4Addr, SocketAddr};
use std::time::{Duration, Instant};

use crate::github::{DomainResult, DomainSpec, ProbeEntry};

/// TCP 连接超时：明显不可达的 IP 快速放弃。
const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
/// 单次请求总超时（含 TLS 握手 + 响应体）。
const REQUEST_TIMEOUT: Duration = Duration::from_secs(8);
/// 每个 IP 的尝试次数（两次都成才算稳；1 次成功只说明碰巧通）。
const TRIALS_PER_IP: usize = 2;
/// 每域名最多实测的候选 IP 数（DoH + 兜底合并后截断，避免拖慢整体）。
const MAX_CANDIDATES_PER_DOMAIN: usize = 6;
/// 全局并发实测上限（同时发出的请求数）。
const MAX_CONCURRENT_PROBES: usize = 8;
/// 每域名结果里保留的 top IP 数（写进 hosts 的映射数）。
pub const TOP_PER_DOMAIN: usize = 3;

/// 排序键：`(Reverse(成功数), 平均耗时微秒)`。成功数大者优先；同成功数时耗时小者优先。
/// 平均耗时以微秒整数量化（避免 f64 不满足 Ord），失败样本记 `u64::MAX`。
type SortKey = (Reverse<usize>, u64);

/// 由「成功数 + 平均耗时」得出排序键（实测与单测共用同一比较逻辑）。
/// 平均耗时以微秒整数量化（避免 f64 不满足 Ord），失败样本记 `u64::MAX`。
fn score_sort_key(ok: usize, avg_seconds: f64) -> SortKey {
    let avg_us = if avg_seconds.is_finite() {
        (avg_seconds * 1_000_000.0).round() as u64
    } else {
        u64::MAX
    };
    (Reverse(ok), avg_us)
}

/// 内容校验：响应体必须是真 GitHub 内容。规则与探测路径成对（见 `DOMAINS`）。
pub fn content_ok(domain: &str, body: &str) -> bool {
    if body.is_empty() {
        return false;
    }
    match domain {
        // 主站页面（未登录时跳 Sign in，也算真 GitHub）
        "github.com" | "gist.github.com" => {
            body.contains("<title>GitHub") || body.contains("<title>Sign in")
        }
        // API 根返回端点描述 JSON
        "api.github.com" => body.contains("current_user_url") || body.contains("rate_limit"),
        // raw 返回真实文件内容；404 页面是 "404: Not Found"
        "raw.githubusercontent.com" => body.len() > 10 && !body.contains("404: Not Found"),
        // 静态资源：favicon 是 svg / html 错误页
        "github.githubassets.com" => body.contains("<svg") || body.contains("DOCTYPE html"),
        // codeload 的 tar 包是二进制；URL 错时返回 "Not Found" 文本
        "codeload.github.com" => body.len() > 20 && !body.contains("Not Found"),
        // 其余（objects/avatars/media/camo/user-images/github.io）：有内容即可，
        // 空体 / 假 "OK" 已被空串检查挡住
        _ => true,
    }
}

/// 实测一个「域名 → IP」，做 `TRIALS_PER_IP` 次，返回成功数与成功样本的平均耗时。
async fn probe_ip(spec: &DomainSpec, ip: &str) -> (usize, f64) {
    let Ok(ipv4) = ip.parse::<Ipv4Addr>() else {
        return (0, f64::MAX);
    };
    // 钉 IP 要在构建期做（ClientBuilder::resolve），所以每个候选 IP 建独立客户端；
    // 底层连接池按客户端隔离，实测阶段量小可接受
    let pinned = reqwest::Client::builder()
        .user_agent("ws-workbench-github-accel")
        .no_proxy()
        .resolve(spec.domain, SocketAddr::new(ipv4.into(), 443))
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(REQUEST_TIMEOUT)
        .build()
        .map_err(|err| format!("创建钉 IP 客户端失败: {err}"));
    let pinned = match pinned {
        Ok(client) => client,
        Err(err) => {
            eprintln!("[github-accel] {err}");
            return (0, f64::MAX);
        }
    };
    let url = format!("https://{}{}", spec.domain, spec.probe_path);

    let mut ok = 0usize;
    let mut total = 0f64;
    for _ in 0..TRIALS_PER_IP {
        let started = Instant::now();
        let success = match pinned.get(&url).send().await {
            Ok(resp) => match resp.text().await {
                Ok(body) => content_ok(spec.domain, &body),
                Err(_) => false,
            },
            Err(_) => false,
        };
        if success {
            ok += 1;
            total += started.elapsed().as_secs_f64();
        }
    }
    let avg = if ok > 0 { total / ok as f64 } else { f64::MAX };
    (ok, avg)
}

/// 对单域名做候选解析 + 实测，产出 [`DomainResult`]。
async fn test_domain(spec: &DomainSpec) -> DomainResult {
    // 候选来源：DoH 优先；DoH 挂了整体落兜底，不足 MAX 再用兜底补
    let mut source = "doh";
    let mut candidates = crate::github::doh::resolve(spec.domain).await;
    if candidates.is_empty() {
        source = "fallback";
    }
    for ip in crate::github::fallback::candidates(spec.domain) {
        if candidates.len() >= MAX_CANDIDATES_PER_DOMAIN {
            break;
        }
        if !candidates.contains(&ip) {
            candidates.push(ip);
        }
    }
    if candidates.is_empty() {
        return DomainResult {
            domain: spec.domain.to_string(),
            source,
            entries: Vec::new(),
            blocked: true,
        };
    }

    // 并发实测：信号量限制同时发出的请求数
    let semaphore = std::sync::Arc::new(tokio::sync::Semaphore::new(MAX_CONCURRENT_PROBES));
    let mut tasks = Vec::with_capacity(candidates.len());
    for ip in &candidates {
        let permit = semaphore.clone().acquire_owned().await;
        let ip = ip.clone();
        let spec = *spec;
        tasks.push(tauri::async_runtime::spawn(async move {
            let _permit = permit; // drop 时归还
            let (ok, avg) = probe_ip(&spec, &ip).await;
            ScoredEntry {
                entry: ProbeEntry {
                    ip,
                    ok_ratio: format!("{ok}/{TRIALS_PER_IP}"),
                    avg_seconds: format!("{avg:.2}"),
                },
                ok,
                avg,
            }
        }));
    }

    let mut scored: Vec<ScoredEntry> = Vec::with_capacity(tasks.len());
    for task in tasks {
        if let Ok(scored_entry) = task.await {
            scored.push(scored_entry);
        }
    }

    // 只留至少成功 1 次的，按排序键取 top
    scored.retain(|s| s.ok > 0);
    scored.sort_by_key(|s| score_sort_key(s.ok, s.avg));
    let entries: Vec<ProbeEntry> = scored
        .into_iter()
        .take(TOP_PER_DOMAIN)
        .map(|s| s.entry)
        .collect();

    let blocked = entries.is_empty();
    DomainResult {
        domain: spec.domain.to_string(),
        source,
        entries,
        blocked,
    }
}

/// 带排序分量的结果条目（`ok`/`avg` 只在内存里用于排序，不进序列化契约）。
struct ScoredEntry {
    entry: ProbeEntry,
    ok: usize,
    avg: f64,
}

/// 对全部域名做测速（域名串行、域名内候选并发；整体耗时可预期）。
pub async fn test_all(specs: &[DomainSpec]) -> Result<crate::github::TestOutcome, String> {
    let mut results = Vec::with_capacity(specs.len());
    let mut reachable_domains = 0usize;
    for spec in specs {
        let result = test_domain(spec).await;
        if !result.blocked {
            reachable_domains += 1;
        }
        results.push(result);
    }
    if reachable_domains == 0 {
        return Ok(crate::github::TestOutcome::all_blocked(results));
    }
    Ok(crate::github::TestOutcome {
        domains: results,
        all_blocked: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_check_rejects_fake_ok_and_accepts_real() {
        assert!(content_ok("github.com", "<html><title>GitHub</title>"));
        assert!(content_ok("github.com", "<title>Sign in to GitHub"));
        assert!(!content_ok("github.com", "OK"));
        assert!(!content_ok("github.com", ""));
        assert!(content_ok("api.github.com", r#"{"current_user_url":"..."}"#));
        assert!(!content_ok("api.github.com", "OK"));
        assert!(content_ok("raw.githubusercontent.com", "# git\nA real readme body"));
        assert!(!content_ok("raw.githubusercontent.com", "404: Not Found"));
        assert!(content_ok("codeload.github.com", "\u{1f}\u{8b}tar binary payload bytes"));
        assert!(!content_ok("codeload.github.com", "Not Found"));
        assert!(content_ok("github.githubassets.com", "<svg xmlns=\"...\"/>"));
        // 未特判的域名：有内容即可
        assert!(content_ok("avatars.githubusercontent.com", "binary-ish"));
        assert!(!content_ok("avatars.githubusercontent.com", ""));
    }

    #[test]
    fn sort_key_prefers_success_then_speed() {
        // 成功数优先
        let two_ok = score_sort_key(2, 1.0);
        let one_ok_fast = score_sort_key(1, 0.01);
        assert!(two_ok < one_ok_fast, "2/2 必须排在 1/0.01s 前");
        // 同成功数时耗时小者优先
        let fast = score_sort_key(2, 0.10);
        let slow = score_sort_key(2, 0.90);
        assert!(fast < slow);
        // 失败条目（MAX）排最后
        let failed = score_sort_key(0, f64::MAX);
        assert!(fast < failed);
        // 排序直接可用
        let mut scored = vec![
            ScoredEntry { entry: ProbeEntry { ip: "9.9.9.9".into(), ok_ratio: "0/2".into(), avg_seconds: "MAX".into() }, ok: 0, avg: f64::MAX },
            ScoredEntry { entry: ProbeEntry { ip: "2.2.2.2".into(), ok_ratio: "2/2".into(), avg_seconds: "0.90".into() }, ok: 2, avg: 0.90 },
            ScoredEntry { entry: ProbeEntry { ip: "1.1.1.1".into(), ok_ratio: "2/2".into(), avg_seconds: "0.10".into() }, ok: 2, avg: 0.10 },
            ScoredEntry { entry: ProbeEntry { ip: "3.3.3.3".into(), ok_ratio: "1/2".into(), avg_seconds: "0.05".into() }, ok: 1, avg: 0.05 },
        ];
        scored.sort_by_key(|s| score_sort_key(s.ok, s.avg));
        let ips: Vec<&str> = scored.iter().map(|s| s.entry.ip.as_str()).collect();
        assert_eq!(ips, vec!["1.1.1.1", "2.2.2.2", "3.3.3.3", "9.9.9.9"]);
    }
}
