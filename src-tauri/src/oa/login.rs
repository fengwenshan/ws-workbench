//! Risen OA 的 CAS 登录：AES 加密账号密码、解析登录页、换 service ticket。
//!
//! 这里只负责拿到 ticket；真正把 cookie 写进浏览器的是浏览器自己兑换 ticket 的那一步。
//! 因此应用**不能**跟随最后的 302，否则 ticket 会被应用消费掉。

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use aes::cipher::{generic_array::GenericArray, BlockEncrypt, KeyInit};
use aes::Aes192;
use base64::Engine as _;
use reqwest::redirect::Policy;
use reqwest::Client;
use reqwest::Url;

use crate::oa::cookies::{CapturingJar, CookiePayload};

pub const CAS_BASE: &str = "https://cas.risencn.com:9501";
/// 用户确认的登录 service，也是成功后的落地页
pub const OA_SERVICE: &str = "https://oa.risencn.com:9508/typt/api/risen/home/index.do";
pub const OA_HOST: &str = "oa.risencn.com";
/// 老 OA 服务：`/risen/email/account/findCountById.do` 在 90 端口
const OA_LEGACY_BASE: &str = "https://oa.risencn.com:90";
/// 项目管理系统 SSO 入口
const RSPRJ_API: &str = "https://oa.risencn.com:9508/rsprj/api";

/// OA 客户端里硬编码的 AES key（24 字节 UTF-8，AES-192）；不是本应用新增的密钥。
const AES_KEY: &[u8] = "杭州瑞成信息技术".as_bytes();

const USER_AGENT: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/158.0.0.0 Safari/537.36";

/// 与 CryptoJS `AES.encrypt(Utf8.parse(value), key, { mode: ECB, padding: Pkcs7 })` 一致。
pub fn encrypt_credential(value: &str) -> Result<String, String> {
    let cipher = Aes192::new_from_slice(AES_KEY)
        .map_err(|err| format!("AES key 非法: {err}"))?;
    let mut data = value.as_bytes().to_vec();
    let padding = 16 - data.len() % 16;
    data.extend(std::iter::repeat(padding as u8).take(padding));

    let mut ciphertext = Vec::with_capacity(data.len());
    for chunk in data.chunks(16) {
        let mut block = *GenericArray::from_slice(chunk);
        cipher.encrypt_block(&mut block);
        ciphertext.extend_from_slice(&block);
    }
    Ok(base64::engine::general_purpose::STANDARD.encode(ciphertext))
}

/// 从 CAS 登录页里取 `<input>` 的 name/value；空 value 的字段跳过。
pub fn parse_hidden_fields(html: &str) -> HashMap<String, String> {
    let mut fields = HashMap::new();
    let lower = html.to_ascii_lowercase();
    let mut cursor = 0;
    while let Some(offset) = lower[cursor..].find("<input") {
        let start = cursor + offset;
        let Some(end_offset) = lower[start..].find('>') else {
            break;
        };
        let end = start + end_offset;
        let tag = &html[start..end];
        if let (Some(name), Some(value)) = (attr_value(tag, "name"), attr_value(tag, "value")) {
            if !name.is_empty() && !value.is_empty() {
                fields.insert(name, value);
            }
        }
        cursor = end + 1;
    }
    fields
}

fn attr_value(tag: &str, name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let mut from = 0;
    while let Some(offset) = lower[from..].find(name) {
        let at = from + offset;
        let boundary = tag[..at]
            .chars()
            .next_back()
            .map(|ch| ch.is_whitespace() || ch == '<')
            .unwrap_or(true);
        if !boundary {
            from = at + name.len();
            continue;
        }
        let after = &tag[at + name.len()..];
        let after = after.trim_start();
        if !after.starts_with('=') {
            from = at + name.len();
            continue;
        }
        let value = after[1..].trim_start();
        let quote = value.chars().next()?;
        if quote == '"' || quote == '\'' {
            let rest = &value[1..];
            let end = rest.find(quote)?;
            return Some(rest[..end].to_string());
        }
        let end = value
            .find(|ch: char| ch.is_whitespace() || ch == '>' || ch == '/')
            .unwrap_or(value.len());
        return Some(value[..end].to_string());
    }
    None
}


/// 把 302 的 `Location` 变成可以交给浏览器的 ticket URL，只允许 OA 域名。
pub fn ticket_from_location(location: &str) -> Result<String, String> {
    let base = reqwest::Url::parse(CAS_BASE).map_err(|err| {
        eprintln!("[oa] CAS 地址非法: {err}");
        "OA 登录地址异常，请稍后重试".to_string()
    })?;
    let url = base.join(location.trim()).map_err(|err| {
        eprintln!("[oa] CAS 跳转地址非法: {err}");
        "OA 登录跳转异常，请稍后重试".to_string()
    })?;
    if url.host_str() != Some(OA_HOST) {
        return Err("CAS 返回的跳转地址不是 OA 域名".to_string());
    }
    let has_ticket = url
        .query_pairs()
        .any(|(key, value)| key == "ticket" && value.starts_with("ST-"));
    if !has_ticket {
        return Err("CAS 跳转里没有 ticket".to_string());
    }
    Ok(url.to_string())
}

fn build_fields(
    hidden: HashMap<String, String>,
    username: &str,
    password: &str,
    usercode: &str,
) -> Result<HashMap<String, String>, String> {
    let mut fields = hidden;
    // CAS 页面的 JS 在 doLogin 成功后把 accounts[0].userCode 填进 usercode；
    // 中文名登录时 userCode 往往不等于登录名，直接用登录名会被 CAS 退回登录页。
    fields.insert("usercode".to_string(), usercode.to_string());
    fields.insert("username".to_string(), encrypt_credential(username)?);
    fields.insert("password".to_string(), encrypt_credential(password)?);
    fields.insert("locale".to_string(), "zh_CN".to_string());
    fields.insert("_eventId".to_string(), "submit".to_string());
    Ok(fields)
}

/// 网络错误统一成一句人话；具体原因只进日志，界面不出现 URL / uuid / reqwest 细节。
const OA_UNREACHABLE: &str = "无法连接 OA";

fn unreachable(context: &str, err: &reqwest::Error) -> String {
    eprintln!("[oa] {context}: {err}");
    OA_UNREACHABLE.to_string()
}

fn client() -> Result<Client, String> {
    crate::updates::ensure_crypto_provider();
    Client::builder()
        .cookie_store(true)
        .redirect(Policy::none())
        .timeout(Duration::from_secs(30))
        .user_agent(USER_AGENT)
        .build()
        .map_err(|err| {
            eprintln!("[oa] 创建 CAS 请求失败: {err}");
            "初始化 OA 登录失败，请重启应用后重试".to_string()
        })
}

fn client_with_jar() -> Result<(Client, CapturingJar), String> {
    crate::updates::ensure_crypto_provider();
    let jar = CapturingJar::new();
    let client = Client::builder()
        .cookie_provider(Arc::new(jar.clone()))
        .redirect(Policy::none())
        .timeout(Duration::from_secs(30))
        .user_agent(USER_AGENT)
        .build()
        .map_err(|err| {
            eprintln!("[oa] 创建 CAS 请求失败: {err}");
            "初始化 OA 登录失败，请重启应用后重试".to_string()
        })?;
    Ok((client, jar))
}

async fn check_login(
    cas_base: &str,
    client: &Client,
    username: &str,
    password: &str,
) -> Result<Option<String>, String> {
    let mut form = HashMap::new();
    form.insert("username", encrypt_credential(username)?);
    form.insert("password", encrypt_credential(password)?);
    let response = client
        .post(format!("{cas_base}/cas/doLogin"))
        .form(&form)
        .send()
        .await
        .map_err(|err| unreachable("CAS 校验请求失败", &err))?;
    let status = response.status();
    if status.is_redirection() {
        return Ok(None);
    }
    if !status.is_success() {
        eprintln!("[oa] CAS 校验账号失败: HTTP {status}");
        return Err("CAS 校验账号失败，请稍后重试".to_string());
    }
    let body = response
        .text()
        .await
        .map_err(|err| unreachable("读取 CAS 校验结果失败", &err))?;
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&body) else {
        return Ok(None);
    };
    if let Some(error) = value
        .get("error")
        .and_then(|error| error.as_str())
        .map(str::trim)
        .filter(|error| !error.is_empty())
    {
        return Err(error.to_string());
    }
    let accounts = value.get("accounts").and_then(|accounts| accounts.as_array());
    let account_count = accounts.map(Vec::len).unwrap_or(0);
    let user_code = accounts
        .and_then(|accounts| accounts.first())
        .and_then(|account| account.get("userCode"))
        .and_then(|code| code.as_str())
        .map(str::trim)
        .filter(|code| !code.is_empty())
        .map(str::to_string);
    eprintln!(
        "[oa] CAS 校验通过：accounts={account_count}，userCode={}",
        if user_code.is_some() { "有" } else { "无" }
    );
    Ok(user_code)
}

/// 走 CAS 登录，返回带 ticket 的 OA 地址。调用方必须**立刻**把它交给浏览器。
pub async fn login_ticket(username: &str, password: &str) -> Result<String, String> {
    login_ticket_at(CAS_BASE, OA_SERVICE, username, password).await
}

/// 可注入 CAS 地址/service 的登录实现：返回 CAS 的跳转地址（含 ticket）。
async fn login_location_at(
    cas_base: &str,
    service: &str,
    username: &str,
    password: &str,
    client: &Client,
) -> Result<String, String> {
    if username.trim().is_empty() || password.is_empty() {
        return Err("账号或密码为空".to_string());
    }
    let cas_usercode = check_login(cas_base, client, username, password).await?;

    let page = client
        .get(format!("{cas_base}/cas/login"))
        .query(&[("service", service)])
        .send()
        .await
        .map_err(|err| unreachable("打开 CAS 登录页失败", &err))?;
    let status = page.status();
    if status.is_redirection() {
        return page
            .headers()
            .get("location")
            .and_then(|value| value.to_str().ok())
            .map(str::to_string)
            .ok_or_else(|| "CAS 已经登录但没返回跳转地址".to_string());
    }
    if !status.is_success() {
        eprintln!("[oa] 打开 CAS 登录页失败: HTTP {status}");
        return Err("打开 CAS 登录页失败，请稍后重试".to_string());
    }
    let html = page
        .text()
        .await
        .map_err(|err| unreachable("读取 CAS 登录页失败", &err))?;
    let hidden = parse_hidden_fields(&html);
    if !hidden.contains_key("execution") {
        return Err("CAS 登录页结构变化，暂时无法登录".to_string());
    }
    let fields = build_fields(
        hidden,
        username,
        password,
        cas_usercode.as_deref().unwrap_or(username),
    )?;

    let response = client
        .post(format!("{cas_base}/cas/login"))
        .query(&[("service", service)])
        .form(&fields)
        .send()
        .await
        .map_err(|err| unreachable("提交 CAS 登录失败", &err))?;
    let status = response.status();
    if status.is_redirection() {
        return response
            .headers()
            .get("location")
            .and_then(|value| value.to_str().ok())
            .map(str::to_string)
            .ok_or_else(|| "CAS 登录后没有返回跳转地址".to_string());
    }
    if status.is_success() {
        let body = response.text().await.unwrap_or_default();
        let hint = if body.contains("修改密码") || body.contains("密码已过期") || body.contains("密码过期") {
            "，CAS 要求先修改密码，请先在浏览器里登录并修改后再试"
        } else if body.contains("验证码") {
            "，CAS 要求验证码，请先在浏览器里完成验证"
        } else if body.contains("锁定") {
            "，CAS 账号可能已被锁定"
        } else {
            "，请检查账号密码或稍后再试"
        };
        return Err(format!("CAS 没有返回 ticket{hint}"));
    }
    eprintln!("[oa] CAS 登录失败: HTTP {status}");
    Err("CAS 登录失败，请稍后重试".to_string())
}

/// 可注入 CAS 地址/service 的实现，供本地 mock 测完整 ticket 流程。
async fn login_ticket_at(
    cas_base: &str,
    service: &str,
    username: &str,
    password: &str,
) -> Result<String, String> {
    let client = client()?;
    let location = login_location_at(cas_base, service, username, password, &client).await?;
    ticket_from_location(&location)
}

/// 跟随 302 直到拿到最终 200 响应体；所有 Set-Cookie 由 jar 捕获。
async fn follow_to_body(client: &Client, start: &str, max_hops: usize) -> Result<String, String> {
    let mut current = Url::parse(start).map_err(|err| {
        eprintln!("[oa] 登录跳转地址非法: {err}");
        "OA 登录跳转异常，请稍后重试".to_string()
    })?;
    for _ in 0..max_hops {
        let response = client
            .get(current.clone())
            .send()
            .await
            .map_err(|err| unreachable("OA 登录跳转请求失败", &err))?;
        let status = response.status();
        if status.is_redirection() {
            let Some(location) = response
                .headers()
                .get("location")
                .and_then(|value| value.to_str().ok())
            else {
                eprintln!("[oa] 登录跳转没有 Location");
                return Err("OA 登录跳转异常，请稍后重试".to_string());
            };
            current = current.join(location).map_err(|err| {
                eprintln!("[oa] 登录跳转地址非法: {err}");
                "OA 登录跳转异常，请稍后重试".to_string()
            })?;
            continue;
        }
        if !status.is_success() {
            eprintln!("[oa] OA 登录跳转失败: HTTP {status}");
            return Err("OA 登录跳转失败，请稍后重试".to_string());
        }
        return response
            .text()
            .await
            .map_err(|err| unreachable("读取 OA 登录响应失败", &err));
    }
    eprintln!("[oa] 登录跳转次数过多");
    Err("OA 登录跳转异常，请稍后重试".to_string())
}

fn extract_uuid(body: &str) -> String {
    let marker = "data:{uuid:\"";
    let Some(start) = body.find(marker) else {
        return String::new();
    };
    let rest = &body[start + marker.len()..];
    let Some(end) = rest.find('"') else {
        return String::new();
    };
    let uuid = &rest[..end];
    if uuid.chars().all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit() || ch == '_') {
        uuid.to_string()
    } else {
        String::new()
    }
}

/// 完整登录：CAS 登录后继续走 Node 端的 `loginV3` / `loginV4` 两段 SSO 交换，
/// 收集 `/typt`、`/rsprj`、CAS 和全局 cookie。返回的列表交给扩展写入浏览器。
pub async fn login_cookies(username: &str, password: &str) -> Result<Vec<CookiePayload>, String> {
    let (client, jar) = client_with_jar()?;
    let location =
        login_location_at(CAS_BASE, OA_SERVICE, username, password, &client).await?;
    let ticket_url = ticket_from_location(&location)?;
    eprintln!("[oa] ticket 已获取，开始跟随 SSO");

    let body = follow_to_body(&client, &ticket_url, 10).await?;
    let uuid = extract_uuid(&body);
    if uuid.is_empty() {
        eprintln!("[oa] CAS 登录响应里没有 uuid");
        return Err("OA 登录响应异常，请稍后重试".to_string());
    }
    eprintln!("[oa] uuid 已解析，开始 loginV3");
    follow_to_body(
        &client,
        &format!("{OA_LEGACY_BASE}/risen/email/account/findCountById.do?uuid={uuid}"),
        10,
    )
    .await
    .map_err(|err| {
        eprintln!("[oa] 同步 OA 登录态失败: {err}");
        err
    })?;

    eprintln!("[oa] loginV3 完成，开始 loginV4");
    follow_to_body(&client, RSPRJ_API, 10)
        .await
        .map_err(|err| {
            eprintln!("[oa] 同步项目管理系统登录态失败: {err}");
            err
        })?;

    let cookies = jar.snapshot();
    eprintln!("[oa] cookie 收集完成: {} 条", cookies.len());
    Ok(cookies)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credential_encryption_matches_crypto_js() {
        assert_eq!(
            encrypt_credential("testuser").unwrap(),
            "mib5ucBofSr6OhTiH4NGXw=="
        );
    }

    #[test]
    fn parse_hidden_fields_handles_reordered_quotes_and_empty_values() {
        let html = r#"
            <form>
              <input id="usercode" name="usercode" type="hidden"/>
              <input type="hidden" name='username' id="username">
              <input type="hidden" name="password" id="password">
              <input type="hidden" name="lt" value="LT-1-abc"/>
              <input value='b514-exec' name='execution' />
              <input name=locale value=zh_CN>
              <input class="username" placeholder="请输入用户名" type="text">
              <input type="hidden" name="_eventId" value="submit"/>
            </form>
        "#;
        let fields = parse_hidden_fields(html);
        assert_eq!(fields.get("lt").map(String::as_str), Some("LT-1-abc"));
        assert_eq!(fields.get("execution").map(String::as_str), Some("b514-exec"));
        assert_eq!(fields.get("locale").map(String::as_str), Some("zh_CN"));
        assert_eq!(fields.get("_eventId").map(String::as_str), Some("submit"));
        assert!(!fields.contains_key("usercode"));
        assert!(!fields.contains_key("username"));
        assert!(!fields.contains_key("password"));
        assert!(!fields.contains_key("placeholder"));
    }

    /// 网络不可达时只返回统一文案，不能把请求 URL / uuid / reqwest 细节带到界面。
    #[test]
    fn network_failure_hides_request_details() {
        let client = client().unwrap();
        let err = tauri::async_runtime::block_on(follow_to_body(
            &client,
            "http://127.0.0.1:1/nope?uuid=ACT_SECRET",
            1,
        ))
        .unwrap_err();
        assert_eq!(err, OA_UNREACHABLE);
        assert!(!err.contains("http"));
        assert!(!err.contains("uuid"));
    }

    #[test]
    fn extract_uuid_reads_login_page_marker() {
        let body = r#"<script>var data:{uuid:"ACT_A879722954BC4FC9A499F0C6FD3859FF"};</script>"#;
        assert_eq!(extract_uuid(body), "ACT_A879722954BC4FC9A499F0C6FD3859FF");
        assert_eq!(extract_uuid("no marker"), "");
        assert_eq!(extract_uuid(r#"data:{uuid:"bad-uuid"}"#), "");
    }

    #[test]
    fn ticket_location_accepts_only_oa_ticket() {
        let ok = ticket_from_location(
            "https://oa.risencn.com:9508/typt/api/risen/home/index.do?ticket=ST-534815-xOayz",
        )
        .unwrap();
        assert!(ok.starts_with("https://oa.risencn.com:9508/"));
        assert!(ok.contains("ticket=ST-"));

        assert!(ticket_from_location(
            "https://oa.risencn.com:9508/typt/api/risen/home/index.do"
        )
        .unwrap_err()
        .contains("ticket"));
        assert!(ticket_from_location("https://evil.example.com/?ticket=ST-1")
            .unwrap_err()
            .contains("不是 OA 域名"));
    }

    #[test]
    fn fields_override_hidden_credentials() {
        let mut hidden = HashMap::new();
        hidden.insert("execution".to_string(), "e1".to_string());
        hidden.insert("usercode".to_string(), "".to_string());
        let fields = build_fields(hidden, "alice", "secret", "usercode-1").unwrap();
        assert_eq!(fields.get("usercode").map(String::as_str), Some("usercode-1"));
        assert_eq!(fields.get("execution").map(String::as_str), Some("e1"));
        let expected = encrypt_credential("alice").unwrap();
        assert_eq!(fields.get("username").map(String::as_str), Some(expected.as_str()));
        assert_ne!(fields.get("password").map(String::as_str), Some("secret"));
    }

    #[test]
    fn mock_cas_returns_ticket_and_reuses_cookie_jar() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        use std::sync::{Arc, Mutex};

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let requests = Arc::new(Mutex::new(Vec::<String>::new()));
        let seen = requests.clone();
        let server = std::thread::spawn(move || {
            for (index, stream) in listener.incoming().enumerate() {
                let mut stream = stream.unwrap();
                let mut buffer = [0u8; 8192];
                let read = stream.read(&mut buffer).unwrap_or(0);
                seen.lock()
                    .unwrap()
                    .push(String::from_utf8_lossy(&buffer[..read]).to_string());
                let (status, headers, body) = match index {
                    0 => (
                        "200 OK",
                        "Content-Type: application/json\r\n",
                        r#"{"num":1,"accounts":[{"userCode":"u-123"}]}"#.to_string(),
                    ),
                    1 => (
                        "200 OK",
                        "Content-Type: text/html\r\nSet-Cookie: JSESSIONID=abc; Path=/cas\r\n",
                        r#"<form><input name="lt" value="LT-1"/><input name="execution" value="e1"/></form>"#.to_string(),
                    ),
                    _ => (
                        "302 Found",
                        "Location: https://oa.risencn.com:9508/typt/api/risen/home/index.do?ticket=ST-mock-1\r\n",
                        String::new(),
                    ),
                };
                let response = format!(
                    "HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(response.as_bytes());
                if index >= 2 {
                    break;
                }
            }
        });

        let ticket = tauri::async_runtime::block_on(login_ticket_at(
            &base,
            OA_SERVICE,
            "alice",
            "secret",
        ))
        .unwrap();
        assert!(ticket.contains("ticket=ST-mock-1"), "{ticket}");
        server.join().unwrap();

        let requests = requests.lock().unwrap();
        assert_eq!(requests.len(), 3, "应该正好三次请求");
        assert!(
            requests[2].to_lowercase().contains("cookie: jsessionid=abc"),
            "提交登录时应带上 CAS cookie: {}",
            requests[2]
        );
        assert!(
            requests[2].contains("usercode=u-123"),
            "提交登录时应使用 doLogin 返回的 userCode: {}",
            requests[2]
        );
    }

    #[test]
    #[ignore = "需要 VPN 访问 CAS；只发一次失败登录"]
    fn cas_rejects_bad_password() {
        let error = tauri::async_runtime::block_on(login_ticket("testuser", "not-the-password"))
            .unwrap_err();
        assert!(error.contains("用户名或者密码错误"), "{error}");
    }

    #[test]
    #[ignore = "需要 VPN 访问 CAS"]
    fn cas_login_page_is_reachable() {
        let html = tauri::async_runtime::block_on(async {
            let client = client()?;
            let response = client
                .get(format!("{CAS_BASE}/cas/login"))
                .query(&[("service", OA_SERVICE)])
                .send()
                .await
                .map_err(|err| format!("连接 CAS 失败: {err}"))?;
            assert_eq!(response.status(), 200);
            response.text().await.map_err(|err| err.to_string())
        })
        .unwrap();
        let fields = parse_hidden_fields(&html);
        assert!(fields.contains_key("execution"), "缺 execution: {fields:?}");
        assert!(fields.contains_key("lt"), "缺 lt");
    }
}
