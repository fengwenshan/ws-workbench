//! 钉钉群通知的命令入口。
//!
//! 打包通知不在这里单独发：它随 `pack_project` / `pack_to_zip` 的返回值一起回去
//! （见 `commands/project.rs`），这里只暴露配置页用的「发送测试消息」。

use crate::dingtalk;

#[tauri::command]
pub async fn dingtalk_test_webhook(webhook: String, secret: Option<String>) -> Result<(), String> {
    let webhook = webhook.trim();
    if webhook.is_empty() {
        return Err("请先填写群机器人 Webhook 地址".to_string());
    }
    dingtalk::test_webhook(webhook, secret.as_deref()).await
}
