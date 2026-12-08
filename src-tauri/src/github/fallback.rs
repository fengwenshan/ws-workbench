//! 内置兜底 IP 快照：DoH 解析不可用时的候选 IP 来源。
//!
//! 数据取自仓库早期 `github-hosts-pick.sh` 在 2026-11-10（杭州移动线路）的实测
//! 结果。IP 会随 GitHub 侧调整而漂移，快照只保证「曾经可用」，不是长期承诺——
//! 正常路径永远是 DoH 解析新鲜 IP，快照只是 DoH 全挂时的最后手段，且候选仍要
//! 过内容校验（假 IP 过不了），所以放进 hosts 不会引入坏映射。
//!
//! 与 [`crate::github::DOMAINS`] 对齐；不在快照里的域名落空时返回空列表。

use std::collections::HashMap;

/// domain → 候选 IP（按当时实测速度排序，快的在前）。
pub fn snapshot() -> HashMap<&'static str, &'static [&'static str]> {
    HashMap::from([
        (
            "github.com",
            &[
                "20.27.177.113",
                "20.175.192.147",
                "140.82.121.4",
                "140.82.121.3",
                "140.82.112.3",
                "140.82.113.3",
            ] as &[&str],
        ),
        (
            "api.github.com",
            &["20.205.243.168", "140.82.112.6", "140.82.113.6"] as &[&str],
        ),
        (
            "codeload.github.com",
            &["20.205.243.165", "140.82.112.9", "140.82.113.9"] as &[&str],
        ),
        (
            "github.githubassets.com",
            &["185.199.108.215", "185.199.109.215", "185.199.110.215"] as &[&str],
        ),
        (
            "raw.githubusercontent.com",
            &[
                "185.199.108.133",
                "185.199.109.133",
                "185.199.110.133",
                "185.199.111.133",
            ] as &[&str],
        ),
        (
            "objects.githubusercontent.com",
            &[
                "185.199.108.133",
                "185.199.109.133",
                "185.199.110.133",
                "185.199.111.133",
            ] as &[&str],
        ),
        (
            "avatars.githubusercontent.com",
            &[
                "185.199.108.133",
                "185.199.109.133",
                "185.199.110.133",
                "185.199.111.133",
            ] as &[&str],
        ),
        (
            "media.githubusercontent.com",
            &[
                "185.199.108.133",
                "185.199.109.133",
                "185.199.110.133",
                "185.199.111.133",
            ] as &[&str],
        ),
        (
            "camo.githubusercontent.com",
            &[
                "185.199.108.133",
                "185.199.109.133",
                "185.199.110.133",
                "185.199.111.133",
            ] as &[&str],
        ),
        (
            "user-images.githubusercontent.com",
            &[
                "185.199.108.133",
                "185.199.109.133",
                "185.199.110.133",
                "185.199.111.133",
            ] as &[&str],
        ),
        (
            "gist.github.com",
            &[
                "20.27.177.113",
                "20.175.192.147",
                "140.82.121.4",
            ] as &[&str],
        ),
        (
            "github.io",
            &[
                "185.199.108.153",
                "185.199.109.153",
                "185.199.110.153",
                "185.199.111.153",
            ] as &[&str],
        ),
    ])
}

/// 取某域名的兜底候选 IP。
pub fn candidates(domain: &str) -> Vec<String> {
    snapshot()
        .get(domain)
        .map(|ips| ips.iter().map(|ip| ip.to_string()).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::github::DOMAINS;

    #[test]
    fn covers_all_domains() {
        for spec in DOMAINS {
            let ips = candidates(spec.domain);
            assert!(
                !ips.is_empty(),
                "{} 必须有兜底候选，否则 DoH 挂掉时无路可走",
                spec.domain
            );
            for ip in &ips {
                assert!(
                    ip.parse::<std::net::Ipv4Addr>().is_ok(),
                    "{ip} 不是合法 IPv4"
                );
            }
        }
    }

    #[test]
    fn no_duplicate_ips_per_domain() {
        for spec in DOMAINS {
            let ips = candidates(spec.domain);
            let mut sorted = ips.clone();
            sorted.sort();
            sorted.dedup();
            assert_eq!(ips.len(), sorted.len(), "{} 有重复候选", spec.domain);
        }
    }

    #[test]
    fn unknown_domain_empty() {
        assert!(candidates("not-a-github-domain.example").is_empty());
    }
}
