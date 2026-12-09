//! GitHub 加速：DoH 解析 + 钉 IP 实测 + 生成/维护系统 hosts 加速块。
//!
//! 思路来自仓库早期的 `github-hosts-pick.sh`（已随本功能进应用而删除）：
//! 对每个 GitHub 域名的候选 IP 做真实 HTTPS 实测（带内容校验，防假 OK 服务器），
//! 按成功率与耗时挑最优，写进系统 hosts 让浏览器 / git 直接走快 IP。
//!
//! 本模块平台无关（只有 HTTPS 请求与字符串处理），写 hosts 复用 [`crate::hosts`]
//! 的提权链路（macOS osascript / Windows RunAs，见 `hosts/file/`）。
//!
//! 命令入口在 [`crate::commands::github`]；状态就是系统 hosts 本身，无持久化数据。

pub mod block;
pub mod doh;
pub mod fallback;
pub mod probe;

/// 参与加速的 GitHub 域名与对应探测路径（证明「真通且返回真 GitHub 内容」）。
///
/// 探测路径与内容校验规则见 [`probe::content_ok`]，两者成对出现。
pub const DOMAINS: &[DomainSpec] = &[
    DomainSpec {
        domain: "github.com",
        probe_path: "/",
    },
    DomainSpec {
        domain: "api.github.com",
        probe_path: "/",
    },
    DomainSpec {
        domain: "raw.githubusercontent.com",
        probe_path: "/git/git/master/README.md",
    },
    DomainSpec {
        domain: "objects.githubusercontent.com",
        probe_path: "/",
    },
    DomainSpec {
        domain: "avatars.githubusercontent.com",
        probe_path: "/",
    },
    DomainSpec {
        domain: "media.githubusercontent.com",
        probe_path: "/",
    },
    DomainSpec {
        domain: "camo.githubusercontent.com",
        probe_path: "/",
    },
    DomainSpec {
        domain: "user-images.githubusercontent.com",
        probe_path: "/",
    },
    DomainSpec {
        domain: "github.githubassets.com",
        probe_path: "/favicons/favicon.svg",
    },
    DomainSpec {
        domain: "codeload.github.com",
        probe_path: "/git/git/tar/refs/heads/master",
    },
    DomainSpec {
        domain: "gist.github.com",
        probe_path: "/",
    },
    DomainSpec {
        domain: "github.io",
        probe_path: "/",
    },
];

/// 单个域名的探测配置。
#[derive(Debug, Clone, Copy)]
pub struct DomainSpec {
    pub domain: &'static str,
    /// 实测时 GET 的路径（能证明真的通且返回正常内容的路径）。
    pub probe_path: &'static str,
}

/// 测速结果里的单个 IP 条目。
#[derive(Debug, Clone, serde::Serialize)]
pub struct ProbeEntry {
    pub ip: String,
    /// 成功次数 / 总尝试次数（如 `2/2`）。
    pub ok_ratio: String,
    /// 成功请求的平均总耗时（秒，两位小数）。
    pub avg_seconds: String,
}

/// 单域名测速结果。
#[derive(Debug, Clone, serde::Serialize)]
pub struct DomainResult {
    pub domain: String,
    /// 候选来源：`doh` = DoH 解析，`fallback` = 内置快照（DoH 全挂时）。
    pub source: &'static str,
    /// 实测通过并排序后的 top IP（每域名最多 3 个）。
    pub entries: Vec<ProbeEntry>,
    /// 该域名全部候选 IP 都失败（SNI 疑似封锁或网络不通）。
    pub blocked: bool,
}

/// 整体测速结果。
#[derive(Debug, Clone, serde::Serialize)]
pub struct TestOutcome {
    pub domains: Vec<DomainResult>,
    /// 所有域名的所有候选都失败——基本是网络不通或全部 SNI 封锁。
    pub all_blocked: bool,
}

impl TestOutcome {
    fn all_blocked(domains: Vec<DomainResult>) -> Self {
        Self {
            domains,
            all_blocked: true,
        }
    }
}

/// 域名表完整性：每个域名必须有探测路径（空路径没法实测）。
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_domain_has_probe_path() {
        assert!(DOMAINS.len() >= 10, "域名表不应缩水: {}", DOMAINS.len());
        for spec in DOMAINS {
            assert!(!spec.domain.is_empty());
            assert!(
                spec.probe_path.starts_with('/'),
                "{} 的探测路径必须以 / 开头",
                spec.domain
            );
        }
        let domains: Vec<_> = DOMAINS.iter().map(|s| s.domain).collect();
        let mut sorted = domains.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(domains.len(), sorted.len(), "域名表不能有重复");
    }
}
