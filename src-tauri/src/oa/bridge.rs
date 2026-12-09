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
                        // 只记方法与路径，不记 token；分不清「没连上」和「连上但 token 不对」时靠这行定位
                        eprintln!(
                            "[oa] 同步服务收到请求: {} token={}",
                            request_url
                                .as_ref()
                                .map(|url| url.path().to_string())
                                .unwrap_or_else(|| path.to_string()),
                            if token_ok { "ok" } else { "invalid" }
                        );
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

/// Chrome 未打包扩展的 ID：扩展目录绝对路径的 SHA-256 前 16 字节，每个 nibble 映射到 a-p。
///
/// 路径按字节参与哈希的形态随平台不同（Windows 是 UTF-16LE，POSIX 是 UTF-8），
/// 见 `crate::oa::id`；按错形态算出来的 ID 与 Chrome 注册的不一致，bridge 页会 404。
pub fn extension_id(managed: &Path) -> Result<String, String> {
    let canonical = dunce::canonicalize(managed)
        .map_err(|err| format!("定位插件目录失败: {err}"))?;
    Ok(crate::oa::id::extension_id(&canonical))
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

    /// 实机冒烟：起真实 bridge，让 Chrome 打开扩展 bridge 页，等扩展自己回调确认。
    /// 只发空 cookie 列表（不改浏览器 cookie），需要本机已加载插件。
    ///
    /// 注意：必须在**中完整性**会话里跑。低完整性（沙箱 / 受限令牌）进程拉起 chrome.exe 时，
    /// UIPI 不让它把 URL 交给已运行的 Chrome，页面根本不会打开，表现为「一个请求都收不到」。
    #[test]
    #[ignore = "打开真实 Chrome 窗口，手动跑"]
    fn real_machine_chrome_confirms_bridge() {
        let managed = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(".config/browser-extensions/risen-oa-chrome");
        assert!(
            managed.join("tabs/bridge.html").is_file(),
            "扩展目录不存在: {}",
            managed.display()
        );
        let id = extension_id(&managed).unwrap();
        let browser = crate::software::browsers()
            .into_iter()
            .find(|browser| browser.name.contains("Chrome"))
            .expect("本机没有探测到 Chrome");

        let bridge = CookieBridge::start(Vec::new()).unwrap();
        let url = bridge.url(&id, "https://oa.risencn.com:9508/rsprj/web/");
        eprintln!(
            "[probe] 浏览器={} 插件 ID={id} 端口={}",
            browser.program.display(),
            bridge.port
        );
        crate::browser_ext::open_url(&browser.id, &url).unwrap();
        match bridge.wait(Duration::from_secs(20)) {
            Ok(()) => eprintln!("[probe] 扩展确认成功"),
            Err(err) => panic!("扩展没有确认: {err}"),
        }
    }
}
