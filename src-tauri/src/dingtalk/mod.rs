//! 钉钉群通知：打包结束后往项目配置的自定义机器人 webhook 发一条 Markdown 消息。
//!
//! 只用群机器人（incoming webhook），不走 OAuth / `dws`：群通知不需要每个使用者
//! 登录，也不依赖本机装任何外部二进制。纯 HTTP，不碰系统 API，所以没有
//! `macos.rs` / `windows.rs` 平台分支。
//!
//! webhook 和加签密钥是凭证：只落在加密的 `payload` 列里，日志和错误文案只出现
//! 脱敏后的 `scheme://host`（见 [`webhook::mask_webhook`]）。

use crate::models::{NotifyOutcome, PackResult, ProjectConfig, ProjectType};

mod webhook;

/// 打包成功（或带错误完成）后发通知。
///
/// 没配 webhook 时返回 `None`：不发请求、不建 HTTP 客户端、不占超时。
pub async fn notify_pack_finished(
    project: &ProjectConfig,
    result: &PackResult,
) -> Option<NotifyOutcome> {
    let webhook = webhook_of(project)?;
    let host = host_name();
    let (title, text) = build_finished(
        &project.name,
        detected_type_label(project),
        result,
        host.as_deref(),
    );

    match webhook::send_markdown(webhook, secret_of(project), &title, &text).await {
        Ok(()) => Some(NotifyOutcome {
            ok: true,
            message: "已发送到钉钉群".to_string(),
        }),
        Err(err) => {
            eprintln!("[dingtalk] 打包完成通知发送失败: {err}");
            Some(NotifyOutcome {
                ok: false,
                message: err,
            })
        }
    }
}

/// 打包直接失败（源目录没了、类型不支持…）后发通知。
///
/// 返回 `Some(错误)` 表示「配了 webhook 但没发出去」，调用方把它并进返回给前端的
/// 错误文案，避免通知失败被静默吞掉；没配 webhook 或发送成功都返回 `None`。
pub async fn notify_pack_failed(project: &ProjectConfig, error: &str) -> Option<String> {
    let webhook = webhook_of(project)?;
    let host = host_name();
    let (title, text) = build_failed(
        &project.name,
        detected_type_label(project),
        error,
        host.as_deref(),
    );

    match webhook::send_markdown(webhook, secret_of(project), &title, &text).await {
        Ok(()) => None,
        Err(err) => {
            eprintln!("[dingtalk] 打包失败通知发送失败: {err}");
            Some(err)
        }
    }
}

/// 「发送测试消息」：配置页点一下就能知道 webhook 通不通，不用真打一次包。
pub async fn test_webhook(webhook: &str, secret: Option<&str>) -> Result<(), String> {
    let host = host_name();
    let mut lines = vec![
        "### 钉钉通知测试".to_string(),
        "- 来自 ws-workbench 的项目打包通知".to_string(),
    ];
    if let Some(host) = host {
        lines.push(format!("- 机器：{host}"));
    }
    webhook::send_markdown(webhook, secret, "钉钉通知测试", &lines.join("\n")).await
}

/// 项目配了 webhook 才算配了通知；只填空白等于没填。
fn webhook_of(project: &ProjectConfig) -> Option<&str> {
    project
        .dingtalk_webhook
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

/// 加签密钥可空；机器人没开加签时是空串或 `None`。
fn secret_of(project: &ProjectConfig) -> Option<&str> {
    project
        .dingtalk_secret
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

/// 主机名只用来在群里区分「谁打的包」；取不到就整行省略，不显示「未知」。
fn host_name() -> Option<String> {
    sysinfo::System::host_name()
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

/// 打包只对 Layui 开放，但失败路径也可能落在别的类型上；未知类型不写这一行。
fn detected_type_label(project: &ProjectConfig) -> Option<&'static str> {
    match crate::packer::detect_project_type(&project.source_dir) {
        ProjectType::Layui => Some("Layui"),
        ProjectType::Vue2 => Some("Vue2"),
        ProjectType::Vue3 => Some("Vue3"),
        ProjectType::React => Some("React"),
        ProjectType::SpringBoot => Some("Spring Boot"),
        ProjectType::Spring => Some("Spring"),
        ProjectType::Struts2 => Some("Struts2"),
        ProjectType::Java => Some("Java"),
        ProjectType::Unknown => None,
    }
}

/// 拼「打包完成」消息。纯函数：主机名和类型由调用方传进来，方便单测。
fn build_finished(
    project_name: &str,
    type_label: Option<&str>,
    result: &PackResult,
    host: Option<&str>,
) -> (String, String) {
    let title = if result.success {
        format!("✅ 打包完成 · {project_name}")
    } else {
        format!("⚠️ 打包完成但有错误 · {project_name}")
    };

    let mut lines = vec![format!("### {title}")];
    if let Some(type_label) = type_label {
        lines.push(format!("- 类型：{type_label}"));
    }
    let mut files = format!("- 文件：{} 个", result.total_files);
    if result.skipped_files > 0 {
        files.push_str(&format!("（跳过 {} 个）", result.skipped_files));
    }
    lines.push(files);
    lines.push(format!("- 耗时：{}", format_elapsed(result.elapsed_ms)));
    lines.push(format!("- 产物：{}", result.output_path));
    if let Some(host) = host {
        lines.push(format!("- 机器：{host}"));
    }
    for error in result.errors.iter().take(2) {
        lines.push(format!("- 错误：{}", truncate(error, 200)));
    }

    (title, lines.join("\n"))
}

/// 拼「打包失败」消息。同样是纯函数。
fn build_failed(
    project_name: &str,
    type_label: Option<&str>,
    error: &str,
    host: Option<&str>,
) -> (String, String) {
    let title = format!("❌ 打包失败 · {project_name}");

    let mut lines = vec![format!("### {title}")];
    if let Some(type_label) = type_label {
        lines.push(format!("- 类型：{type_label}"));
    }
    lines.push(format!("- 原因：{}", truncate(error, 200)));
    if let Some(host) = host {
        lines.push(format!("- 机器：{host}"));
    }

    (title, lines.join("\n"))
}

/// 毫秒转成人看的时间：不足 1 秒写 `860ms`，否则保留一位小数写 `3.2s`。
fn format_elapsed(ms: u64) -> String {
    if ms < 1000 {
        format!("{ms}ms")
    } else {
        format!("{:.1}s", ms as f64 / 1000.0)
    }
}

/// 按字符截断（不能按字节切，中文会切出半个字符）。
fn truncate(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max_chars).collect();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pack_result(success: bool, errors: Vec<String>) -> PackResult {
        PackResult {
            success,
            total_files: 128,
            copied_files: 120,
            skipped_files: 4,
            elapsed_ms: 3_200,
            errors,
            output_path: "/tmp/out/dist".to_string(),
            notify: None,
        }
    }

    #[test]
    fn finished_message_contains_expected_fields() {
        let result = pack_result(true, vec![]);
        let (title, text) = build_finished("后台管理", Some("Layui"), &result, Some("mac-1"));

        assert_eq!(title, "✅ 打包完成 · 后台管理");
        assert!(text.starts_with("### ✅ 打包完成 · 后台管理"));
        assert!(text.contains("- 类型：Layui"), "{text}");
        assert!(text.contains("- 文件：128 个（跳过 4 个）"), "{text}");
        assert!(text.contains("- 耗时：3.2s"), "{text}");
        assert!(text.contains("- 产物：/tmp/out/dist"), "{text}");
        assert!(text.contains("- 机器：mac-1"), "{text}");
        assert!(!text.contains("- 错误："), "{text}");
    }

    #[test]
    fn finished_message_omits_unknown_type_and_host() {
        let result = pack_result(true, vec![]);
        let (_, text) = build_finished("项目", None, &result, None);

        assert!(!text.contains("- 类型："), "{text}");
        assert!(!text.contains("- 机器："), "{text}");
    }

    #[test]
    fn finished_message_reports_partial_errors() {
        let result = pack_result(false, vec!["复制失败: a.js".to_string()]);
        let (title, text) = build_finished("项目", Some("Layui"), &result, None);

        assert_eq!(title, "⚠️ 打包完成但有错误 · 项目");
        assert!(text.contains("- 错误：复制失败: a.js"), "{text}");
    }

    #[test]
    fn failed_message_truncates_long_reason() {
        let long = "错".repeat(500);
        let (title, text) = build_failed("项目", Some("Layui"), &long, Some("mac-1"));

        assert_eq!(title, "❌ 打包失败 · 项目");
        assert!(text.contains("- 原因："), "{text}");
        // 200 个字符 + 省略号
        assert!(text.contains(&format!("- 原因：{}…", "错".repeat(200))), "{text}");
    }

    #[test]
    fn elapsed_uses_ms_below_one_second() {
        assert_eq!(format_elapsed(860), "860ms");
        assert_eq!(format_elapsed(1_000), "1.0s");
        assert_eq!(format_elapsed(12_345), "12.3s");
    }

    #[test]
    fn missing_source_dir_yields_no_type_label() {
        // 源目录没了（失败通知的常见场景）时识别为 Unknown，不写「类型」行也不 panic
        let project = sample_project();
        assert!(detected_type_label(&project).is_none());
    }

    #[test]
    fn blank_webhook_means_no_notification() {
        let mut project = sample_project();
        project.dingtalk_webhook = Some("   ".to_string());
        assert!(webhook_of(&project).is_none());
        project.dingtalk_webhook = Some(" https://example.com/x ".to_string());
        assert_eq!(webhook_of(&project), Some("https://example.com/x"));
    }

    #[test]
    fn blank_secret_treated_as_missing() {        let mut project = sample_project();
        project.dingtalk_secret = Some("".to_string());
        assert!(secret_of(&project).is_none());
        project.dingtalk_secret = Some(" SECabc ".to_string());
        assert_eq!(secret_of(&project), Some("SECabc"));
    }

    fn sample_project() -> ProjectConfig {
        ProjectConfig {
            id: "p1".to_string(),
            name: "项目".to_string(),
            source_dir: "/tmp/not-exists-for-test".to_string(),
            output_dir: "/tmp/not-exists-for-test-dist".to_string(),
            created_at: String::new(),
            updated_at: String::new(),
            note: String::new(),
            attachments: Vec::new(),
            pack_exclude: None,
            pack_skip_spaced_dirs: true,
            pack_skip_spaced_files: true,
            pack_reveal_output: true,
            dingtalk_webhook: None,
            dingtalk_secret: None,
            dingtalk_keyword: None,
        }
    }
}
