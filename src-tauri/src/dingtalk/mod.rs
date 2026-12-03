//! 钉钉群消息：对本机 `dws`（DingTalk Workspace CLI）的薄封装。
//!
//! 打包结束发通知、发 zip 文件都走这里；将来别的地方要发消息，直接调
//! [`send_markdown`] / [`send_file`]，不要再各写一份命令行拼接。
//!
//! 为什么不是直接打钉钉 OpenAPI：文件消息要企业内部应用的 accessToken、
//! 媒体上传、机器人编码三套东西，`dws` 已经封好了，还自带登录态与密钥链管理。
//! 代价是使用者本机要装 `dws` 并 `dws auth login` 一次——`status()` 会把这两件事
//! 的状态如实报给界面。

pub mod cli;

pub use cli::GroupOption;

use std::path::Path;

use crate::models::{NotifyOutcome, PackResult, ProjectConfig, ProjectType};

/// 本机 dws 的可用状态，供设置页 / 配置页展示。
#[derive(Debug, Clone, serde::Serialize)]
pub struct Status {
    pub installed: bool,
    pub version: Option<String>,
    pub authenticated: bool,
    /// 给用户看的一句话（未安装时给安装命令，未登录时给登录命令）
    pub message: String,
}

/// 探测 dws 是否安装、是否已登录。
///
/// 只读本地快照（`auth status --readonly`），不触发刷新、不卡认证锁。
pub fn status() -> Status {
    let Some(bin) = cli::locate() else {
        return Status {
            installed: false,
            version: None,
            authenticated: false,
            message: "未找到 dws 命令，请先安装：npm i -g dingtalk-workspace-cli".to_string(),
        };
    };

    let version = cli::version(&bin);
    match cli::auth_status(&bin) {
        Ok(auth) if auth.authenticated => Status {
            installed: true,
            version,
            authenticated: true,
            message: "钉钉已登录".to_string(),
        },
        Ok(auth) => Status {
            installed: true,
            version,
            authenticated: false,
            message: if auth.message.trim().is_empty() {
                "钉钉未登录，请先执行 dws auth login".to_string()
            } else {
                format!("钉钉未登录（{}），请先执行 dws auth login", auth.message)
            },
        },
        Err(err) => Status {
            installed: true,
            version,
            authenticated: false,
            message: err.user_message(),
        },
    }
}

/// 以当前登录用户身份发一条 Markdown 群消息。
pub fn send_markdown(
    chat_id: &str,
    title: &str,
    content: &str,
    ai_tag: bool,
) -> Result<(), String> {
    let bin = cli::locate().ok_or_else(|| cli::Error::NotInstalled.user_message())?;
    cli::send_markdown(&bin, chat_id, title, content, ai_tag).map_err(|err| err.user_message())
}

/// 以当前登录用户身份把本地文件发到群（钉钉里显示为可下载附件）。
pub fn send_file(chat_id: &str, file: &Path, ai_tag: bool) -> Result<(), String> {
    let bin = cli::locate().ok_or_else(|| cli::Error::NotInstalled.user_message())?;
    cli::send_file(&bin, chat_id, file, ai_tag).map_err(|err| err.user_message())
}

/// 按关键词搜群，供配置页的群选择器使用。
pub fn search_groups(query: &str) -> Result<Vec<cli::GroupOption>, String> {
    let bin = cli::locate().ok_or_else(|| cli::Error::NotInstalled.user_message())?;
    cli::search_groups(&bin, query).map_err(|err| err.user_message())
}

/// 配置页的「发送测试」：发一条固定文案，验证群 ID 和登录态。
pub fn send_test(chat_id: &str) -> Result<(), String> {
    let mut lines = vec!["### 钉钉通知测试".to_string(), "- 来自 ws-workbench".to_string()];
    if let Some(host) = host_name() {
        lines.push(format!("- 机器：{host}"));
    }
    send_markdown(chat_id, "钉钉通知测试", &lines.join("\n"), true)
}

/// 打包结束后发消息。
///
/// - ZIP 打包成功：把产物文件本身发进群（这是主要用法）
/// - 其它情况（普通打包成功、带错误完成、产物丢了）：发一条 Markdown 说明
///
/// 返回 `None` 表示项目没配群，什么都不用发。
pub fn notify_pack_finished(
    project: &ProjectConfig,
    result: &PackResult,
    as_zip: bool,
) -> Option<NotifyOutcome> {
    let chat_id = chat_id_of(project)?;

    let ai_tag = project.dingtalk_ai_tag;

    if as_zip && result.success {
        let file = Path::new(&result.output_path);
        if file.is_file() {
            let size = file.metadata().map(|meta| meta.len()).unwrap_or(0);
            if size <= cli::MAX_FILE_BYTES {
                return Some(match send_file(chat_id, file, ai_tag) {
                    Ok(()) => NotifyOutcome {
                        ok: true,
                        message: "已把 zip 发到钉钉群".to_string(),
                    },
                    Err(message) => {
                        eprintln!("[dingtalk] 发送 zip 失败: {message}");
                        NotifyOutcome { ok: false, message }
                    }
                });
            }

            // 超过钉钉 20MB 文件上限：不硬传（必然失败还慢），改发文字并说明原因
            let note = format!(
                "zip {:.1} MB 超过钉钉 20MB 文件上限，未发送文件；已改为发送文字通知",
                size as f64 / 1024.0 / 1024.0
            );
            let host = host_name();
            let (title, text) = build_finished(
                &project.name,
                detected_type_label(project),
                result,
                host.as_deref(),
            );
            return Some(match send_markdown(chat_id, &title, &text, ai_tag) {
                Ok(()) => NotifyOutcome {
                    ok: false,
                    message: note,
                },
                Err(message) => NotifyOutcome {
                    ok: false,
                    message: format!("{note}；文字通知也没发出去：{message}"),
                },
            });
        }
    }

    let host = host_name();
    let (title, text) = build_finished(
        &project.name,
        detected_type_label(project),
        result,
        host.as_deref(),
    );
    Some(match send_markdown(chat_id, &title, &text, ai_tag) {
        Ok(()) => NotifyOutcome {
            ok: true,
            message: "已发送到钉钉群".to_string(),
        },
        Err(message) => {
            eprintln!("[dingtalk] 打包完成通知发送失败: {message}");
            NotifyOutcome { ok: false, message }
        }
    })
}

/// 打包直接失败（源目录没了、类型不支持…）后发一条文字说明。
///
/// 返回 `Some(错误)` 表示「配了群但没发出去」，调用方并进返回给前端的错误文案，
/// 避免通知失败被静默吞掉；没配群或发送成功都返回 `None`。
pub fn notify_pack_failed(project: &ProjectConfig, error: &str) -> Option<String> {
    let chat_id = chat_id_of(project)?;
    let host = host_name();
    let (title, text) = build_failed(
        &project.name,
        detected_type_label(project),
        error,
        host.as_deref(),
    );

    match send_markdown(chat_id, &title, &text, project.dingtalk_ai_tag) {
        Ok(()) => None,
        Err(message) => {
            eprintln!("[dingtalk] 打包失败通知发送失败: {message}");
            Some(message)
        }
    }
}

/// 项目配了群才算配了通知；只填空白等于没填。
fn chat_id_of(project: &ProjectConfig) -> Option<&str> {
    project
        .dingtalk_chat_id
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

/// 主机名只用来在群里区分「谁打的包」；取不到就整行省略。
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
            pack_as_zip: true,
            pack_reveal_output: true,
            dingtalk_chat_id: None,
            dingtalk_chat_name: None,
            dingtalk_ai_tag: true,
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
        assert!(detected_type_label(&sample_project()).is_none());
    }

    #[test]
    fn blank_chat_id_means_no_notification() {
        let mut project = sample_project();
        project.dingtalk_chat_id = Some("   ".to_string());
        assert!(chat_id_of(&project).is_none());
        project.dingtalk_chat_id = Some(" cid123 ".to_string());
        assert_eq!(chat_id_of(&project), Some("cid123"));
    }

    /// 用本机真实 dws 跑一次状态探测，验证版本号与登录态的解析没跟真实输出脱节。
    /// 不联网、不发送；没设 WS_DWS_PATH 时直接跳过。
    #[test]
    #[ignore = "需要本机真实 dws：WS_DWS_PATH=/path/to/dws cargo test --lib -- --ignored real_dws"]
    fn real_dws_status_smoke() {
        if std::env::var_os("WS_DWS_PATH").is_none() {
            return;
        }
        let status = status();
        assert!(status.installed, "{}", status.message);
        assert!(status.version.is_some(), "应解析出版本号");
    }

    /// 没配群时，任何打包路径都不该去碰 CLI（本机没装 dws 也不会报错）。
    #[test]
    fn no_chat_id_skips_sending_entirely() {
        let project = sample_project();
        assert!(notify_pack_finished(&project, &pack_result(true, vec![]), true).is_none());
        assert!(notify_pack_failed(&project, "源目录不存在").is_none());
    }
}
