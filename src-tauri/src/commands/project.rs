//! 项目打包、校验、类型与版本控制识别命令。

use tauri::AppHandle;

use crate::models::*;
use crate::packer;

#[tauri::command]
pub async fn pack_project(
    app: AppHandle,
    project: ProjectConfig,
    default_exclude: Vec<String>,
) -> Result<PackResult, String> {
    let packed = packer::pack_project(&app, &project, &default_exclude);
    with_dingtalk_notify(&project, packed).await
}

#[tauri::command]
pub async fn pack_to_zip(
    app: AppHandle,
    project: ProjectConfig,
    default_exclude: Vec<String>,
) -> Result<PackResult, String> {
    let packed = packer::pack_to_zip(&app, &project, &default_exclude);
    with_dingtalk_notify(&project, packed).await
}

/// 打包结束后按项目配置发钉钉群通知。
///
/// 通知**不改变打包结果**：包已经打好就照常返回 `Ok`，发送失败只体现在
/// `PackResult.notify` 里；打包本身失败时，通知失败会并进错误文案，不让它被静默吞掉。
async fn with_dingtalk_notify(
    project: &ProjectConfig,
    packed: Result<PackResult, String>,
) -> Result<PackResult, String> {
    match packed {
        Ok(mut pack) => {
            let notify = crate::dingtalk::notify_pack_finished(project, &pack).await;
            pack.notify = notify;
            Ok(pack)
        }
        Err(err) => match crate::dingtalk::notify_pack_failed(project, &err).await {
            Some(notify_err) => Err(format!("{err}\n钉钉通知失败：{notify_err}")),
            None => Err(err),
        },
    }
}

#[tauri::command]
pub fn validate_project(project: ProjectConfig) -> ProjectValidation {
    packer::validate_project(&project)
}

#[tauri::command]
pub fn detect_project_type(source_dir: String) -> ProjectType {
    packer::detect_project_type(&source_dir)
}

#[tauri::command]
pub fn detect_vcs(source_dir: String) -> VcsInfo {
    packer::detect_vcs(&source_dir)
}

/// 快速搜索用：批量读取项目的 Git / SVN 信息（顺序与入参一一对应）。
///
/// 单独开一个异步命令而不是让前端并发调用 `detect_vcs`：同步命令跑在主线程上，
/// 项目一多（SVN 还要等一次 `svn info`）会把界面卡住。这里放进阻塞线程池，
/// 单个目录读失败只影响它自己的结果，不会中断整批。
#[tauri::command]
pub async fn detect_vcs_many(source_dirs: Vec<String>) -> Vec<VcsInfo> {
    tauri::async_runtime::spawn_blocking(move || {
        source_dirs
            .iter()
            .map(|dir| packer::detect_vcs(dir))
            .collect::<Vec<_>>()
    })
    .await
    .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(webhook: Option<&str>) -> ProjectConfig {
        ProjectConfig {
            id: "p1".to_string(),
            name: "测试项目".to_string(),
            source_dir: "/tmp/not-exists-for-notify-test".to_string(),
            output_dir: "/tmp/not-exists-for-notify-test-dist".to_string(),
            created_at: String::new(),
            updated_at: String::new(),
            note: String::new(),
            attachments: Vec::new(),
            pack_exclude: None,
            pack_skip_spaced_dirs: true,
            pack_skip_spaced_files: true,
            pack_reveal_output: true,
            dingtalk_webhook: webhook.map(str::to_string),
            dingtalk_secret: None,
            dingtalk_keyword: None,
        }
    }

    fn packed() -> PackResult {
        PackResult {
            success: true,
            total_files: 3,
            copied_files: 3,
            skipped_files: 0,
            elapsed_ms: 10,
            errors: Vec::new(),
            output_path: "/tmp/out".to_string(),
            notify: None,
        }
    }

    #[tokio::test]
    async fn no_webhook_leaves_pack_result_untouched() {
        let out = with_dingtalk_notify(&project(None), Ok(packed()))
            .await
            .unwrap();
        assert!(out.notify.is_none());
        assert_eq!(out.copied_files, 3);
    }

    /// 地址写错时通知必定失败；但包已经打好，返回值仍然是 Ok。
    #[tokio::test]
    async fn notify_failure_never_fails_the_pack() {
        let out = with_dingtalk_notify(&project(Some("not a url")), Ok(packed()))
            .await
            .unwrap();
        let notify = out.notify.expect("配了 webhook 就应有通知结果");
        assert!(!notify.ok);
        assert!(notify.message.contains("格式不正确"), "{}", notify.message);
        assert_eq!(out.copied_files, 3);
    }

    /// 打包本身失败时，通知失败要并进错误文案，不能静默。
    #[tokio::test]
    async fn pack_error_mentions_notify_failure() {
        let err = with_dingtalk_notify(&project(Some("not a url")), Err("源目录不存在".to_string()))
            .await
            .unwrap_err();
        assert!(err.contains("源目录不存在"), "{err}");
        assert!(err.contains("钉钉通知失败"), "{err}");
    }

    #[tokio::test]
    async fn pack_error_unchanged_without_webhook() {
        let err = with_dingtalk_notify(&project(None), Err("源目录不存在".to_string()))
            .await
            .unwrap_err();
        assert_eq!(err, "源目录不存在");
    }
}
