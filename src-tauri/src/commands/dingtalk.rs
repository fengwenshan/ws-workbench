//! 钉钉相关命令：状态探测、发送测试、群搜索。
//!
//! 真正的发送能力封装在 `crate::dingtalk`，这里只做参数校验和线程池调度：
//! `dws` 是子进程，不能直接跑在 async 线程上。

use crate::dingtalk;
use crate::dingtalk::GroupOption;

/// 探测本机 dws 是否安装、是否已登录。
#[tauri::command]
pub async fn dingtalk_status() -> dingtalk::Status {
    tauri::async_runtime::spawn_blocking(dingtalk::status)
        .await
        .unwrap_or_else(|err| dingtalk::Status {
            installed: false,
            version: None,
            authenticated: false,
            message: format!("检测 dws 失败: {err}"),
        })
}

/// 往指定群发一条测试消息。
#[tauri::command]
pub async fn dingtalk_test_send(chat_id: String) -> Result<(), String> {
    let chat_id = chat_id.trim().to_string();
    if chat_id.is_empty() {
        return Err("请先填写群 ID".to_string());
    }
    tauri::async_runtime::spawn_blocking(move || dingtalk::send_test(&chat_id))
        .await
        .map_err(|err| format!("发送任务失败: {err}"))?
}

/// 按关键词搜群，给配置页的群选择器用。
#[tauri::command]
pub async fn dingtalk_search_groups(query: String) -> Result<Vec<GroupOption>, String> {
    let query = query.trim().to_string();
    if query.is_empty() {
        return Err("请先输入群名关键词".to_string());
    }
    tauri::async_runtime::spawn_blocking(move || dingtalk::search_groups(&query))
        .await
        .map_err(|err| format!("搜索任务失败: {err}"))?
}
