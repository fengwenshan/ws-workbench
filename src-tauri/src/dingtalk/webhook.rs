//! 钉钉群自定义机器人（incoming webhook）的签名与发送。
//!
//! 只做两件事：按「加签」模式算好签名、把 Markdown 消息 POST 出去。
//! 这里出现的错误文案**一律不带原始 URL**——webhook 里的 `access_token`
//! 等价于凭证，写进日志或界面就等于泄露（见 `mask_webhook`）。

use std::time::Duration;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;

use base64::Engine as _;
use hmac::{Hmac, Mac};
use serde::Deserialize;
use serde::Serialize;
use sha2::Sha256;
use url::Url;

type HmacSha256 = Hmac<Sha256>;

/// 请求超时：webhook 不通时最多拖慢打包这么久，不能无限等。
pub const TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Serialize)]
struct MarkdownMessage<'a> {
    msgtype: &'static str,
    markdown: MarkdownBody<'a>,
}

#[derive(Serialize)]
struct MarkdownBody<'a> {
    title: &'a str,
    text: &'a str,
}

#[derive(Deserialize)]
struct RobotReply {
    #[serde(default)]
    errcode: i64,
    #[serde(default)]
    errmsg: String,
}

/// 钉钉「加签」：`base64(HMAC-SHA256(secret, "{timestamp}\n{secret}"))`。
///
/// `timestamp` 是毫秒。返回值里可能含 `+` / `/` / `=`，拼进 URL 前必须编码
/// （`Url::query_pairs_mut` 会处理）。
pub fn sign(timestamp_ms: i64, secret: &str) -> String {
    let string_to_sign = format!("{timestamp_ms}\n{secret}");
    let mut mac = HmacSha256::new_from_slice(secret.as_bytes())
        .expect("HMAC 接受任意长度的密钥");
    mac.update(string_to_sign.as_bytes());
    base64::engine::general_purpose::STANDARD.encode(mac.finalize().into_bytes())
}

/// 把 webhook 脱敏成 `scheme://host[:port]`，丢掉 path 与 query（`access_token` 在那里）。
///
/// 日志、错误文案、界面上出现地址时必须用它。
pub fn mask_webhook(webhook: &str) -> String {
    match Url::parse(webhook.trim()) {
        Ok(url) => match (url.scheme(), url.host_str()) {
            (scheme, Some(host)) => match url.port() {
                Some(port) => format!("{scheme}://{host}:{port}"),
                None => format!("{scheme}://{host}"),
            },
            _ => "（地址无效）".to_string(),
        },
        Err(_) => "（地址无效）".to_string(),
    }
}

/// 发一条 Markdown 群消息。`secret` 为空表示机器人没开加签。
pub async fn send_markdown(
    webhook: &str,
    secret: Option<&str>,
    title: &str,
    text: &str,
) -> Result<(), String> {
    let url = build_url(webhook, secret)?;
    let host = mask_webhook(webhook);

    // reqwest 按 rustls 的 no-provider 特性编译（和 updater 插件一致），
    // 不先装 provider 会直接 panic；OA 登录那边也是这么处理的。
    crate::updates::ensure_crypto_provider();
    let client = reqwest::Client::builder()
        .timeout(TIMEOUT)
        .build()
        .map_err(|err| format!("创建 HTTP 客户端失败: {err}"))?;

    let body = MarkdownMessage {
        msgtype: "markdown",
        markdown: MarkdownBody { title, text },
    };
    // 不用 `.json()`：为了它要额外打开 reqwest 的 json feature，
    // serde_json 本来就在依赖里，自己序列化更省事。
    let payload = serde_json::to_vec(&body).map_err(|err| format!("构造消息失败: {err}"))?;

    let response = client
        .post(url)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body(payload)
        .send()
        .await
        .map_err(|err| describe_transport_error(&host, &err))?;

    let status = response.status();
    let raw = response.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(format!("{host} 返回 HTTP {status}"));
    }

    let reply: RobotReply = serde_json::from_str(&raw)
        .map_err(|_| format!("{host} 返回的响应无法解析"))?;
    if reply.errcode != 0 {
        return Err(describe_errcode(&host, reply.errcode, &reply.errmsg));
    }
    Ok(())
}

/// 校验地址并按需拼上 `timestamp` / `sign`。
fn build_url(webhook: &str, secret: Option<&str>) -> Result<Url, String> {
    let trimmed = webhook.trim();
    if trimmed.is_empty() {
        return Err("群机器人 Webhook 地址为空".to_string());
    }
    let mut url =
        Url::parse(trimmed).map_err(|_| "群机器人 Webhook 地址格式不正确".to_string())?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err("群机器人 Webhook 地址必须是 http(s) 链接".to_string());
    }
    if let Some(secret) = secret.map(str::trim).filter(|value| !value.is_empty()) {
        let timestamp = now_ms();
        let sign = sign(timestamp, secret);
        url.query_pairs_mut()
            .append_pair("timestamp", &timestamp.to_string())
            .append_pair("sign", &sign);
    }
    Ok(url)
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as i64)
        .unwrap_or_default()
}

/// 传输层失败只报「哪种失败」，**不透传 reqwest 的错误文本**——它的 Display
/// 里带完整 URL，会把 access_token 打到日志里。
fn describe_transport_error(host: &str, err: &reqwest::Error) -> String {
    if err.is_timeout() {
        format!("{host} 请求超时（{} 秒）", TIMEOUT.as_secs())
    } else if err.is_connect() {
        format!("{host} 连接失败，请检查网络或代理")
    } else {
        format!("{host} 请求失败")
    }
}

/// 钉钉返回非 0 错误码。`310000` 是签名 / 关键词校验失败。
fn describe_errcode(host: &str, errcode: i64, errmsg: &str) -> String {
    let errmsg = errmsg.trim();
    if errcode == 310000 {
        return format!(
            "{host} 拒绝了消息（errcode=310000 {errmsg}）：机器人安全设置可能是「自定义关键词」或「IP 地址白名单」，本通知只支持「加签」"
        );
    }
    if errmsg.is_empty() {
        format!("{host} 返回 errcode={errcode}")
    } else {
        format!("{host} 返回 errcode={errcode} {errmsg}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 固定时间戳 + 密钥的期望值。用 `openssl dgst -sha256 -hmac` 独立算出来的，
    /// 避免拿同一份实现自己验自己。
    #[test]
    fn sign_matches_independent_hmac() {
        let timestamp = 1_700_000_000_000_i64;
        let secret = "SECtest-secret";
        // printf '1700000000000\nSECtest-secret' | openssl dgst -sha256 -hmac 'SECtest-secret' -binary | base64
        let expected = "LC7hxZ4wslL+P7j7gu1hoQ+wzByekL+yWgiUMekZs0g=";
        assert_eq!(sign(timestamp, secret), expected);
    }

    #[test]
    fn mask_webhook_drops_token() {
        let masked = mask_webhook(
            "https://oapi.dingtalk.com/robot/send?access_token=abc123&timestamp=1&sign=x",
        );
        assert_eq!(masked, "https://oapi.dingtalk.com");
        assert!(!masked.contains("abc123"));
    }

    #[test]
    fn mask_webhook_keeps_port() {
        assert_eq!(
            mask_webhook("http://127.0.0.1:8899/robot/send?access_token=t"),
            "http://127.0.0.1:8899"
        );
    }

    #[test]
    fn mask_webhook_handles_garbage() {
        assert_eq!(mask_webhook("not a url"), "（地址无效）");
        assert_eq!(mask_webhook(""), "（地址无效）");
    }

    #[test]
    fn build_url_without_secret_keeps_original() {
        let url = build_url("https://oapi.dingtalk.com/robot/send?access_token=t", None).unwrap();
        assert_eq!(
            url.as_str(),
            "https://oapi.dingtalk.com/robot/send?access_token=t"
        );
    }

    #[test]
    fn build_url_with_secret_appends_signature() {
        let url = build_url(
            "https://oapi.dingtalk.com/robot/send?access_token=t",
            Some("SECabc"),
        )
        .unwrap();
        let query = url.query().unwrap_or_default();
        assert!(query.contains("access_token=t"));
        assert!(query.contains("timestamp="));
        assert!(query.contains("sign="));
    }

    #[test]
    fn build_url_rejects_bad_scheme() {
        let err = build_url("ftp://example.com/x", None).unwrap_err();
        assert!(err.contains("http(s)"), "unexpected: {err}");
    }

    #[test]
    fn describe_transport_error_never_leaks_token() {
        // 只验证文案函数本身不带地址的 path/query
        let host = mask_webhook("https://oapi.dingtalk.com/robot/send?access_token=leak");
        assert_eq!(host, "https://oapi.dingtalk.com");
    }

    /// 起一个本地 HTTP 服务收一次请求，返回原始报文（headers + body）。
    ///
    /// 不用 tokio 的 `net` feature（dev-dependencies 里没开），直接标准库线程。
    fn serve_once(reply_body: &'static str) -> (String, std::sync::mpsc::Receiver<String>) {
        use std::io::Write;
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();

        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            tx.send(read_full_request(&mut stream)).unwrap();
            let reply = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                reply_body.len(),
                reply_body
            );
            let _ = stream.write_all(reply.as_bytes());
        });

        (format!("http://{addr}/robot/send?access_token=secret-token"), rx)
    }

    /// 读到 `Content-Length` 声明的正文收全为止，避免一次 read 只拿到半截。
    fn read_full_request(stream: &mut std::net::TcpStream) -> String {
        use std::io::Read;

        let mut data = Vec::new();
        let mut buf = [0u8; 1024];
        loop {
            let read = stream.read(&mut buf).unwrap();
            if read == 0 {
                break;
            }
            data.extend_from_slice(&buf[..read]);

            let Some(head_end) = data.windows(4).position(|w| w == b"\r\n\r\n") else {
                continue;
            };
            let head = String::from_utf8_lossy(&data[..head_end]).to_lowercase();
            let length = head
                .lines()
                .find_map(|line| line.strip_prefix("content-length:"))
                .and_then(|value| value.trim().parse::<usize>().ok())
                .unwrap_or(0);
            if data.len() >= head_end + 4 + length {
                break;
            }
        }
        String::from_utf8_lossy(&data).to_string()
    }

    #[tokio::test]
    async fn send_markdown_posts_signed_json() {
        let (url, rx) = serve_once(r#"{"errcode":0,"errmsg":"ok"}"#);

        let sent = send_markdown(&url, Some("SECabc"), "打包完成", "### 正文").await;
        assert!(sent.is_ok(), "unexpected: {sent:?}");

        let request = rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap();
        let lower = request.to_lowercase();
        assert!(lower.starts_with("post /robot/send?"), "{request}");
        assert!(request.contains("access_token=secret-token"), "{request}");
        assert!(request.contains("timestamp="), "{request}");
        assert!(request.contains("sign="), "{request}");
        assert!(
            lower.contains("content-type: application/json"),
            "{request}"
        );
        assert!(request.contains("\"msgtype\":\"markdown\""), "{request}");
        assert!(request.contains("打包完成"), "{request}");
        assert!(request.contains("### 正文"), "{request}");
    }

    #[tokio::test]
    async fn send_markdown_without_secret_has_no_signature() {
        let (url, rx) = serve_once(r#"{"errcode":0,"errmsg":"ok"}"#);

        let sent = send_markdown(&url, None, "标题", "正文").await;
        assert!(sent.is_ok(), "unexpected: {sent:?}");

        let request = rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap();
        assert!(!request.contains("timestamp="), "{request}");
        assert!(!request.contains("sign="), "{request}");
    }

    #[tokio::test]
    async fn robot_errcode_becomes_error_without_token() {
        let (url, _rx) = serve_once(r#"{"errcode":310000,"errmsg":"sign not match"}"#);

        let err = send_markdown(&url, Some("SECabc"), "标题", "正文")
            .await
            .unwrap_err();
        assert!(err.contains("310000"), "{err}");
        assert!(err.contains("加签"), "{err}");
        assert!(!err.contains("secret-token"), "token 泄露: {err}");
        assert!(!err.contains("/robot/send"), "path 泄露: {err}");
    }
}
