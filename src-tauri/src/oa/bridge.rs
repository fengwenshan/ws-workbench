//! 把登录期间收集到的 cookie 通过一次性 loopback 服务交给浏览器扩展。
//!
//! 扩展只负责 `chrome.cookies.set`；账号密码和 CAS 登录逻辑都不在这里，
//! 也不在扩展里。服务只监听 127.0.0.1、随机端口、一次性 token、15 秒后退出。

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::oa::cookies::CookiePayload;

#[derive(Serialize)]
struct CookieResponse {
    cookies: Vec<CookiePayload>,
}

pub struct CookieBridge {
    pub port: u16,
    pub token: String,
    rx: Receiver<Result<(), String>>,
}

impl CookieBridge {
    /// 启动一次性 cookie 服务；调用方拿到 port/token 后打开扩展 bridge 页。
    pub fn start(cookies: Vec<CookiePayload>) -> Result<Self, String> {
        let listener = TcpListener::bind("127.0.0.1:0")
            .map_err(|err| format!("启动登录状态同步服务失败: {err}"))?;
        listener
            .set_nonblocking(true)
            .map_err(|err| format!("启动登录状态同步服务失败: {err}"))?;
        let port = listener
            .local_addr()
            .map_err(|err| format!("读取同步服务端口失败: {err}"))?
            .port();
        let token = uuid::Uuid::new_v4().simple().to_string();
        let body = serde_json::to_vec(&CookieResponse { cookies })
            .map_err(|err| format!("序列化登录状态失败: {err}"))?;
        let expected_token = token.clone();
        let (tx, rx) = mpsc::channel();

        thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(15);
            while Instant::now() < deadline {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                        let mut buffer = [0u8; 4096];
                        let read = stream.read(&mut buffer).unwrap_or(0);
                        let request = String::from_utf8_lossy(&buffer[..read]);
                        let first = request.lines().next().unwrap_or("");
                        let path = first.split_whitespace().nth(1).unwrap_or("");
                        if first.starts_with("OPTIONS ") {
                            write_response(&mut stream, "204 No Content", b"", false);
                            continue;
                        }
                        let request_url = url::Url::parse(&format!("http://127.0.0.1{path}")).ok();
                        let token_ok = request_url
                            .as_ref()
                            .map(|url| {
                                url.query_pairs()
                                    .any(|(key, value)| key == "token" && value == expected_token)
                            })
                            .unwrap_or(false);
                        if !token_ok {
                            write_response(&mut stream, "403 Forbidden", b"{}", true);
                            continue;
                        }
                        match request_url.as_ref().map(|url| url.path()) {
                            Some("/cookies") => {
                                write_response(&mut stream, "200 OK", &body, true);
                            }
                            Some("/done") => {
                                write_response(&mut stream, "204 No Content", b"", false);
                                let _ = tx.send(Ok(()));
                                break;
                            }
                            Some("/failed") => {
                                let message = request_url
                                    .as_ref()
                                    .and_then(|url| {
                                        url.query_pairs()
                                            .find(|(key, _)| key == "error")
                                            .map(|(_, value)| value.into_owned())
                                    })
                                    .unwrap_or_else(|| "插件写入 cookie 失败".to_string());
                                write_response(&mut stream, "204 No Content", b"", false);
                                let _ = tx.send(Err(message));
                                break;
                            }
                            _ => write_response(&mut stream, "404 Not Found", b"{}", true),
                        }
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(50));
                    }
                    Err(_) => break,
                }
            }
        });

        Ok(Self { port, token, rx })
    }

    /// 等扩展确认写入结果；成功 Ok，失败/超时返回错误原因。
    pub fn wait(&self, timeout: Duration) -> Result<(), String> {
        match self.rx.recv_timeout(timeout) {
            Ok(result) => result,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                Err("插件没有在 8 秒内确认写入 cookie".to_string())
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                Err("登录状态同步服务已结束".to_string())
            }
        }
    }

    pub fn url(&self, extension_id: &str, target: &str) -> String {
        let mut query = url::form_urlencoded::Serializer::new(String::new());
        query.append_pair("port", &self.port.to_string());
        query.append_pair("token", &self.token);
        query.append_pair("target", target);
        format!(
            "chrome-extension://{extension_id}/tabs/bridge.html?{}",
            query.finish()
        )
    }
}

fn write_response(stream: &mut TcpStream, status: &str, body: &[u8], json: bool) {
    let content_type = if json {
        "application/json; charset=utf-8"
    } else {
        "text/plain; charset=utf-8"
    };
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nAccess-Control-Allow-Origin: *\r\nAccess-Control-Allow-Methods: GET, OPTIONS\r\nAccess-Control-Allow-Headers: Content-Type\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body);
    let _ = stream.flush();
}

/// Chrome 未打包扩展的 ID：绝对路径的 SHA-256 前 16 字节，每个 nibble 映射到 a-p。
// TODO(platform-verify:windows): 未打包扩展 ID 依赖 dunce 规范化后的 Windows 路径格式；验证步骤：Windows 装 0.0.2 插件后点登录，期望 bridge 页能打开并同步 7 条 cookie；期望：OA 首页与 /rsprj/web/ 直接登录。
pub fn extension_id(managed: &Path) -> Result<String, String> {
    let canonical = dunce::canonicalize(managed)
        .map_err(|err| format!("定位插件目录失败: {err}"))?;
    let digest = Sha256::digest(canonical.to_string_lossy().as_bytes());
    let mut id = String::with_capacity(32);
    for byte in &digest[..16] {
        id.push((b'a' + (byte >> 4)) as char);
        id.push((b'a' + (byte & 0x0f)) as char);
    }
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extension_id_is_chrome_unpacked_format() {
        let dir = std::env::temp_dir().join(format!("ws-ext-id-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let id = extension_id(&dir).unwrap();
        assert_eq!(id.len(), 32);
        assert!(id.chars().all(|ch| ('a'..='p').contains(&ch)));
        std::fs::remove_dir_all(&dir).ok();
    }
}
