//! 「GitHub 加速」的 Tauri 命令层：参数 / 错误翻译，业务在 [`crate::github`]。
//!
//! 命令名与 `lib.rs` 的 `generate_handler!` 一一对应：
//! `github_accel_status` / `github_accel_test` / `github_accel_apply` / `github_accel_remove`。
//! 写 hosts 走 [`crate::hosts::file`] 的提权链路（授权框等待期间不能卡 WebView 主线程），
//! 与 `commands/hosts.rs` 相同，统一 `spawn_blocking`。
//!
//! 无持久化状态：加速块在不在系统 hosts 里就是唯一事实源，前端每次进页签查 status。

use serde::{Deserialize, Serialize};

use crate::github::block::{self, HostEntry};
use crate::hosts::{self, file, store, HostsSaveResult};

/// 加速块当前状态（读系统 hosts 而来）。
#[derive(Debug, Clone, Serialize)]
pub struct GithubAccelStatus {
    /// 系统 hosts 里存在完整的加速块
    pub active: bool,
    /// 块的生成时间（`YYYY-MM-DD HH:MM:SS`，无块或残缺时为空）
    pub generated_at: String,
    /// 块内映射条数
    pub entry_count: usize,
    /// 块内域名
    pub domains: Vec<String>,
    /// 系统 hosts 路径（展示用）
    pub hosts_path: String,
}

/// `github_accel_apply` 的入参条目：前端从测速结果里选定的「域名 → IP 列表」。
#[derive(Debug, Clone, Deserialize)]
pub struct AccelSelection {
    pub domain: String,
    pub ips: Vec<String>,
}

/// 查询加速状态。
fn status_impl() -> Result<GithubAccelStatus, String> {
    let content = file::read_hosts().unwrap_or_default();
    let (entries, generated_at) = match block::parse_block(&content) {
        Some((entries, at)) => (entries, at),
        None => (Vec::new(), None),
    };
    Ok(GithubAccelStatus {
        active: !entries.is_empty(),
        generated_at: generated_at.unwrap_or_default(),
        entry_count: entries.len(),
        domains: entries.iter().map(|e| e.domain.clone()).collect(),
        hosts_path: file::hosts_path().to_string_lossy().to_string(),
    })
}

#[tauri::command]
pub async fn github_accel_status() -> Result<GithubAccelStatus, String> {
    tauri::async_runtime::spawn_blocking(status_impl)
        .await
        .map_err(|err| format!("读取加速状态失败：{err}"))?
}

/// 执行测速（只读网络，不写 hosts）。
#[tauri::command]
pub async fn github_accel_test() -> Result<crate::github::TestOutcome, String> {
    crate::github::probe::test_all(crate::github::DOMAINS).await
}

/// 应用前校验：域名必须是内置域名表里的，IP 必须是合法 IPv4，列表非空。
/// hosts 是系统级文件，前端传来的任何内容都要在这里过一遍再拼进文件。
fn validate_selection(selections: &[AccelSelection]) -> Result<Vec<HostEntry>, String> {
    let known: std::collections::HashSet<&str> =
        crate::github::DOMAINS.iter().map(|s| s.domain).collect();
    let mut entries = Vec::new();
    for selection in selections {
        if !known.contains(selection.domain.as_str()) {
            return Err(format!("未知域名: {}", selection.domain));
        }
        if selection.ips.is_empty() {
            return Err(format!("{} 没有可用的 IP", selection.domain));
        }
        for ip in &selection.ips {
            ip.parse::<std::net::Ipv4Addr>()
                .map_err(|_| format!("{} 不是合法 IPv4 地址", ip))?;
            entries.push(HostEntry {
                ip: ip.clone(),
                domain: selection.domain.clone(),
            });
        }
    }
    if entries.is_empty() {
        return Err("没有要写入的加速条目".to_string());
    }
    Ok(entries)
}

/// 把前端选定的映射写进系统 hosts 加速块（读 → 改块 → 校验 → 备份 → 提权写）。
// TODO(platform-verify:windows): 整链路的 UAC 弹窗 + hosts 写入 + DNS flush 是否正常（github
// 模块本身平台无关，写入复用 hosts/file/windows.rs）；验证步骤：Windows 实机加速页点「测试」
// 选几个地址后点「应用」，在 UAC 弹窗点「是」；期望：弹窗只出现一次、hosts 里出现
// `ws-workbench: github-accel (begin/end)` 块、返回「已刷新 DNS 缓存」，再点「移除」块消失且
// 提示刷新成功。UAC 无法在 CI / 沙箱里验证；验收通过后删除本 TODO。
fn apply_impl(selections: &[AccelSelection]) -> Result<HostsSaveResult, String> {
    let entries = validate_selection(selections)?;

    let (current, current_bytes) = read_current_hosts()?;
    let generated_at = hosts::format_ms(hosts::now_ms());
    let updated = block::append_block(&current, &entries, &generated_at);
    hosts::validate_content(&updated)?;

    // 内容没变（重复应用同一结果）就不重复弹授权框
    if updated == current {
        return Ok(noop_result(&current, "加速块内容与当前 hosts 一致，无需写入"));
    }

    let backup_id = backup_bytes(&current_bytes)?;
    let outcome = file::write_hosts(&updated)?;
    let message = if outcome.flushed_dns {
        "已写入 GitHub 加速条目，并已刷新 DNS 缓存".to_string()
    } else {
        "已写入 GitHub 加速条目；DNS 缓存刷新失败，如有解析异常请手动刷新".to_string()
    };
    Ok(HostsSaveResult {
        saved: true,
        path: file::hosts_path().to_string_lossy().to_string(),
        backup_id,
        line_count: hosts::count_lines(&updated),
        size: updated.len(),
        flushed_dns: outcome.flushed_dns,
        message,
    })
}

#[tauri::command]
pub async fn github_accel_apply(selections: Vec<AccelSelection>) -> Result<HostsSaveResult, String> {
    let owned = selections;
    tauri::async_runtime::spawn_blocking(move || apply_impl(&owned))
        .await
        .map_err(|err| format!("应用加速任务失败：{err}"))?
}

/// 移除加速块（读 → 删块 → 校验 → 备份 → 提权写回）。
fn remove_impl() -> Result<HostsSaveResult, String> {
    let (current, current_bytes) = read_current_hosts()?;
    let updated = block::strip_block(&current);
    if updated == current {
        return Ok(noop_result(&current, "当前 hosts 里没有加速块，无需移除"));
    }
    hosts::validate_content(&updated)?;

    let backup_id = backup_bytes(&current_bytes)?;
    let outcome = file::write_hosts(&updated)?;
    let message = if outcome.flushed_dns {
        "已移除 GitHub 加速条目，并已刷新 DNS 缓存".to_string()
    } else {
        "已移除 GitHub 加速条目；DNS 缓存刷新失败，如有解析异常请手动刷新".to_string()
    };
    Ok(HostsSaveResult {
        saved: true,
        path: file::hosts_path().to_string_lossy().to_string(),
        backup_id,
        line_count: hosts::count_lines(&updated),
        size: updated.len(),
        flushed_dns: outcome.flushed_dns,
        message,
    })
}

#[tauri::command]
pub async fn github_accel_remove() -> Result<HostsSaveResult, String> {
    tauri::async_runtime::spawn_blocking(remove_impl)
        .await
        .map_err(|err| format!("移除加速任务失败：{err}"))?
}

// ===== 与 commands/hosts.rs 相同的文件读写辅助（复制而非共享：两边都极薄，
// 且 hosts.rs 的实现针对「整文件编辑」语义，这里针对「块编辑」语义） =====

/// 读当前 hosts 文本 + 原始字节（备份与比较用同一份快照）。
fn read_current_hosts() -> Result<(String, Vec<u8>), String> {
    let bytes = file::read_hosts_bytes()?;
    let text = String::from_utf8(bytes.clone()).map_err(|_| {
        "hosts 文件不是 UTF-8 编码，暂不支持加速写入（避免写坏原有内容）；请先手动把文件转成 UTF-8"
            .to_string()
    })?;
    Ok((text, bytes))
}

/// 写前备份（文件不存在时不产生空备份）。
fn backup_bytes(bytes: &[u8]) -> Result<String, String> {
    if !file::hosts_exists() {
        return Ok(String::new());
    }
    Ok(store::create_backup(bytes)?.id)
}

/// 无写入的结果（内容一致 / 无块可删）。
fn noop_result(current: &str, message: &str) -> HostsSaveResult {
    HostsSaveResult {
        saved: false,
        path: file::hosts_path().to_string_lossy().to_string(),
        backup_id: String::new(),
        line_count: hosts::count_lines(current),
        size: current.len(),
        flushed_dns: false,
        message: message.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_rejects_unknown_domain() {
        let bad = vec![AccelSelection {
            domain: "evil.example".into(),
            ips: vec!["1.2.3.4".into()],
        }];
        let err = validate_selection(&bad).unwrap_err();
        assert!(err.contains("未知域名"));
    }

    #[test]
    fn validate_rejects_bad_ip_and_empty() {
        let bad_ip = vec![AccelSelection {
            domain: "github.com".into(),
            ips: vec!["999.1.1.1".into()],
        }];
        assert!(validate_selection(&bad_ip).is_err());

        let empty_ips = vec![AccelSelection {
            domain: "github.com".into(),
            ips: vec![],
        }];
        let err = validate_selection(&empty_ips).unwrap_err();
        assert!(err.contains("没有可用"));

        assert!(validate_selection(&[]).is_err());
    }

    #[test]
    fn validate_accepts_known_domain_ipv4() {
        let good = vec![AccelSelection {
            domain: "github.com".into(),
            ips: vec!["20.27.177.113".into(), "140.82.121.4".into()],
        }];
        let entries = validate_selection(&good).expect("应通过");
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].domain, "github.com");
        // 拼进块后的内容确实包含映射
        let content = block::append_block("", &entries, "t");
        assert!(content.contains("20.27.177.113 github.com"));
    }
}
