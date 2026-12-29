//! 局域网分享命令（设计文档 4.1）。
//!
//! 命令层只做参数转交：运行期状态都在 `crate::lanshare::LanShareState` 里，
//! 事件由后台线程推给前端。

use tauri::{AppHandle, Manager};

use crate::lanshare::{ChatMessage, LanShareConversation, LanShareSnapshot, LanShareState};

fn state(app: &AppHandle) -> Result<tauri::State<'_, LanShareState>, String> {
    app.try_state::<LanShareState>()
        .ok_or_else(|| "局域网分享状态未初始化".to_string())
}

/// 页面初始化 / 手动刷新
#[tauri::command]
pub fn lan_share_snapshot(app: AppHandle) -> Result<LanShareSnapshot, String> {
    Ok(state(&app)?.snapshot())
}

/// 未读总数（首次加载用；后续变化走 `lan-share://unread` 事件订阅）
#[tauri::command]
pub fn lan_share_unread_total(app: AppHandle) -> Result<u32, String> {
    Ok(state(&app)?.total_unread())
}

/// 修改设备名（空串回退主机名）
#[tauri::command]
pub fn lan_share_set_alias(app: AppHandle, alias: String) -> Result<LanShareSnapshot, String> {
    state(&app)?.set_alias(&app, &alias)
}

/// 指定接收目录（`null` / 空串回退默认目录）
#[tauri::command]
pub fn lan_share_set_download_dir(
    app: AppHandle,
    dir: Option<String>,
) -> Result<LanShareSnapshot, String> {
    state(&app)?.set_download_dir(&app, dir)
}

/// 设置发现广播使用的本机地址（`null` / 空串 = 全部网卡自动）
#[tauri::command]
pub fn lan_share_set_discovery_ip(
    app: AppHandle,
    ip: Option<String>,
) -> Result<LanShareSnapshot, String> {
    state(&app)?.set_discovery_ip(&app, ip)
}

/// 接受 / 拒绝待接收请求
#[tauri::command]
pub fn lan_share_respond_offer(
    app: AppHandle,
    offer_id: String,
    accept: bool,
) -> Result<(), String> {
    state(&app)?.respond_offer(&app, &offer_id, accept)
}

/// 向指定设备发送文件；立即返回 transfer_id，进度走 `lan-share://send-progress` 事件
#[tauri::command]
pub fn lan_share_send_files(
    app: AppHandle,
    peer_fingerprint: String,
    paths: Vec<String>,
) -> Result<String, String> {
    state(&app)?.send_files(&app, &peer_fingerprint, paths)
}

/// 聊天列表：持久化会话 + 运行期在线状态（左侧机器列表）
#[tauri::command]
pub fn lan_share_conversations(app: AppHandle) -> Result<Vec<LanShareConversation>, String> {
    state(&app)?.conversations()
}

/// 某个会话的历史消息（时间正序，最多 200 条）
#[tauri::command]
pub fn lan_share_messages(app: AppHandle, peer_id: String) -> Result<Vec<ChatMessage>, String> {
    state(&app)?.messages(&peer_id)
}

/// 发送一条文本消息：本地先落库并返回，投递在后台线程，结果由事件推送
#[tauri::command]
pub fn lan_share_send_chat(
    app: AppHandle,
    peer_id: String,
    text: String,
) -> Result<ChatMessage, String> {
    state(&app)?.send_chat(&app, &peer_id, &text)
}

/// 清空某个会话的未读
#[tauri::command]
pub fn lan_share_mark_read(app: AppHandle, peer_id: String) -> Result<(), String> {
    state(&app)?.mark_read(&app, &peer_id)
}

/// 删除本机会话与聊天记录（对方不受影响）；`delete_files` 时同时删除本机收到的文件。
#[tauri::command]
pub fn lan_share_delete_conversation(
    app: AppHandle,
    peer_id: String,
    delete_files: bool,
) -> Result<(), String> {
    state(&app)?.delete_conversation(&app, &peer_id, delete_files)
}

/// 删除单条消息（仅本机聊天记录；对方设备不受影响，本机已收到的文件不删除）。
#[tauri::command]
pub fn lan_share_delete_message(
    app: AppHandle,
    peer_id: String,
    message_id: String,
) -> Result<(), String> {
    state(&app)?.delete_message(&app, &peer_id, &message_id)
}

/// 该会话里本机收到的、还带落盘路径的文件数量
#[tauri::command]
pub fn lan_share_conversation_attachment_count(
    app: AppHandle,
    peer_id: String,
) -> Result<u32, String> {
    state(&app)?.attachment_count(&peer_id)
}

/// 删除本机收到的文件但保留聊天记录；返回实际删除的文件数。
#[tauri::command]
pub fn lan_share_delete_attachments(app: AppHandle, peer_id: String) -> Result<u32, String> {
    state(&app)?.delete_attachments(&app, &peer_id)
}

/// 读系统剪贴板：文件列表优先，其次图片；返回暂存后的本地路径。
#[tauri::command]
pub fn lan_share_import_clipboard_files(app: AppHandle) -> Result<Vec<String>, String> {
    crate::lanshare::outbox::clipboard_paths(&app)
}

/// 拖拽文件（只有字节没有路径）：落暂存目录后走常规文件发送。
#[tauri::command]
pub fn lan_share_send_dropped_files(
    app: AppHandle,
    peer_id: String,
    files: Vec<crate::lanshare::outbox::DroppedFileInput>,
) -> Result<String, String> {
    state(&app)?.send_dropped_files(&app, &peer_id, &files)
}

/// 设置 / 清除本机给某台设备起的备注（只在本机显示，不广播给对端）。
/// `remark` 传空串表示删除备注。
#[tauri::command]
pub fn lan_share_set_peer_remark(
    app: AppHandle,
    peer_id: String,
    remark: String,
) -> Result<LanShareSnapshot, String> {
    state(&app)?.set_peer_remark(&app, &peer_id, &remark)
}

/// LANLink 运行日志（内存环形缓冲，进程退出即消失）。
#[tauri::command]
pub fn lan_share_logs(max_lines: Option<usize>) -> Vec<crate::lanshare::logs::LanLogLine> {
    crate::lanshare::logs::read(max_lines.unwrap_or(200))
}

/// 图片预览的体积上限：超过就退回文件卡，不把几十 MB 的 base64 塞进 webview。
const IMAGE_PREVIEW_MAX_BYTES: u64 = 20 * 1024 * 1024;

/// 按扩展名认图片类型；认不出就不做强转，一律当普通文件。
fn image_mime_for(path: &std::path::Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "gif" => Some("image/gif"),
        "webp" => Some("image/webp"),
        "bmp" => Some("image/bmp"),
        _ => None,
    }
}

/// 读本机图片并转成 data URL：文件不在了 / 不是图片 / 体积过大都返回 `None`。
///
/// 只认扩展名白名单，并且先看 metadata 再读内容——聊天里绝大多数是截图，
/// 真读进来的也就几百 KB；`<img src>` 走 data URL 不需要开全局 asset 协议。
fn read_image_data_url(path: &str) -> Option<String> {
    use base64::Engine as _;

    let target = std::path::Path::new(path);
    let mime = image_mime_for(target)?;
    let meta = std::fs::metadata(target).ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > IMAGE_PREVIEW_MAX_BYTES {
        return None;
    }
    let bytes = std::fs::read(target).ok()?;
    Some(format!(
        "data:{mime};base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    ))
}

/// 聊天里图片文件的本机预览。
///
/// 发出方指向本机源文件、接收方指向落盘结果，两边都能预览；文件被「删除附件」
/// 或用户自己删掉后返回 `None`，前端继续显示原来的文件卡。
#[tauri::command]
pub async fn lan_share_image_preview(path: String) -> Result<Option<String>, String> {
    tauri::async_runtime::spawn_blocking(move || read_image_data_url(&path))
        .await
        .map_err(|err| format!("读取图片失败: {err}"))
}

/// 清空 LANLink 内存日志。
#[tauri::command]
pub fn lan_share_clear_logs() {
    crate::lanshare::logs::clear();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;

    fn scratch_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "ws-lan-image-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("创建临时目录");
        dir
    }

    #[test]
    fn image_preview_returns_data_url_for_png() {
        let dir = scratch_dir("png");
        let file = dir.join("shot.png");
        let mut handle = std::fs::File::create(&file).expect("创建文件");
        handle.write_all(b"89504e470d0a1a0a").expect("写文件");
        drop(handle);

        let url = read_image_data_url(file.to_str().unwrap()).expect("应返回 data URL");
        assert!(url.starts_with("data:image/png;base64,"), "实际: {url}");

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn image_preview_skips_missing_non_image_and_deleted() {
        let dir = scratch_dir("skip");

        // 文件不存在
        assert!(read_image_data_url(dir.join("gone.png").to_str().unwrap()).is_none());

        // 非图片扩展名
        let text = dir.join("note.txt");
        std::fs::write(&text, b"hello").expect("写文件");
        assert!(read_image_data_url(text.to_str().unwrap()).is_none());

        // 空图片文件
        let empty = dir.join("empty.jpg");
        std::fs::write(&empty, b"").expect("写文件");
        assert!(read_image_data_url(empty.to_str().unwrap()).is_none());

        std::fs::remove_dir_all(&dir).ok();
    }
}
