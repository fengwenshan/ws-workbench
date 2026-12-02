//! CAS/OA 登录期间的 cookie 捕获与交付模型。
//!
//! 应用用 `cookie_store` 作为 HTTP 客户端的 cookie jar；登录完成后把 cookie 的
//! 有效域 / 路径 / 属性导出，交给浏览器扩展用 `chrome.cookies.set` 写入。
//! 这里不处理账号密码，只处理已经由服务端下发的 cookie。

use std::sync::{Arc, Mutex};

use cookie_store::{CookieDomain, CookieExpiration, CookieStore};
use reqwest::header::HeaderValue;
use reqwest::Url;
use serde::Serialize;

/// 一条要写进浏览器的 cookie。字段名与扩展侧 `chrome.cookies.set` 对齐。
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CookiePayload {
    /// `chrome.cookies.set` 的 URL；host + path 由 cookie 的有效域/路径拼出
    pub url: String,
    pub name: String,
    pub value: String,
    /// 只有 Domain 型 cookie 才带；host-only 时省略
    #[serde(skip_serializing_if = "Option::is_none")]
    pub domain: Option<String>,
    pub path: Option<String>,
    pub secure: bool,
    pub http_only: bool,
    /// Unix 秒；session cookie 省略
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expiration_date: Option<i64>,
    /// no_restriction / lax / strict；未设置时省略
    #[serde(skip_serializing_if = "Option::is_none")]
    pub same_site: Option<String>,
}

/// 共享的捕获 jar：既给 reqwest 当 CookieStore，又能在登录后导出全部 cookie。
#[derive(Clone)]
pub struct CapturingJar {
    store: Arc<Mutex<CookieStore>>,
}

impl CapturingJar {
    pub fn new() -> Self {
        Self {
            store: Arc::new(Mutex::new(CookieStore::new())),
        }
    }

    pub fn snapshot(&self) -> Vec<CookiePayload> {
        let store = match self.store.lock() {
            Ok(store) => store,
            Err(poisoned) => poisoned.into_inner(),
        };
        store
            .iter_unexpired()
            .filter_map(|cookie| {
                let (host, domain) = match &cookie.domain {
                    CookieDomain::HostOnly(host) => (host.clone(), None),
                    CookieDomain::Suffix(domain) => {
                        let normalized = domain.trim_start_matches('.').to_string();
                        (normalized.clone(), Some(normalized))
                    }
                    // 未成功落库的 cookie 不应出现在这里；跳过而不是造一个错误的域
                    _ => return None,
                };
                let path = cookie.path.to_string();
                let path = if path.is_empty() { "/".to_string() } else { path };
                let expiration_date = match cookie.expires {
                    CookieExpiration::AtUtc(datetime) => Some(datetime.unix_timestamp()),
                    CookieExpiration::SessionEnd => None,
                };
                let same_site = match cookie.same_site() {
                    Some(cookie::SameSite::Strict) => Some("strict".to_string()),
                    Some(cookie::SameSite::Lax) => Some("lax".to_string()),
                    Some(cookie::SameSite::None) => Some("no_restriction".to_string()),
                    None => None,
                };
                Some(CookiePayload {
                    url: format!("https://{host}{path}"),
                    name: cookie.name().to_string(),
                    value: cookie.value().to_string(),
                    domain,
                    path: Some(path),
                    secure: cookie.secure().unwrap_or(false),
                    http_only: cookie.http_only().unwrap_or(false),
                    expiration_date,
                    same_site,
                })
            })
            .collect()
    }
}

impl Default for CapturingJar {
    fn default() -> Self {
        Self::new()
    }
}

impl reqwest::cookie::CookieStore for CapturingJar {
    fn set_cookies(
        &self,
        cookie_headers: &mut dyn Iterator<Item = &HeaderValue>,
        url: &Url,
    ) {
        let mut store = match self.store.lock() {
            Ok(store) => store,
            Err(poisoned) => poisoned.into_inner(),
        };
        for header in cookie_headers {
            if let Ok(text) = header.to_str() {
                let _ = store.parse(text, url);
            }
        }
    }

    fn cookies(&self, url: &Url) -> Option<HeaderValue> {
        let store = match self.store.lock() {
            Ok(store) => store,
            Err(poisoned) => poisoned.into_inner(),
        };
        let values: Vec<String> = store
            .matches(url)
            .iter()
            .map(|cookie| format!("{}={}", cookie.name(), cookie.value()))
            .collect();
        if values.is_empty() {
            None
        } else {
            HeaderValue::from_str(&values.join("; ")).ok()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::cookie::CookieStore as _;

    fn header(value: &str) -> HeaderValue {
        HeaderValue::from_str(value).unwrap()
    }

    fn url(value: &str) -> Url {
        Url::parse(value).unwrap()
    }

    #[test]
    fn snapshot_keeps_host_only_and_domain_cookies() {
        let jar = CapturingJar::new();
        let oa_url = url("https://oa.risencn.com:9508/typt/login");
        let cas_url = url("https://cas.risencn.com:9501/cas/login");
        let headers = vec![
            header("JSESSIONID=oa-session; Path=/typt; Secure; HttpOnly"),
            header("TGC=tgc-value; Domain=.risencn.com; Path=/cas/; Secure; HttpOnly; SameSite=Lax"),
        ];
        let mut headers = headers.iter();
        jar.set_cookies(&mut headers, &oa_url);

        let cas_headers = vec![
            header("JSESSIONID=cas-session; Path=/cas; Secure; HttpOnly"),
            header("TGC=tgc-value; Domain=.risencn.com; Path=/cas/; Secure; HttpOnly; SameSite=Lax"),
        ];
        let mut cas_headers = cas_headers.iter();
        jar.set_cookies(&mut cas_headers, &cas_url);

        let cookies = jar.snapshot();
        let oa = cookies
            .iter()
            .find(|cookie| cookie.name == "JSESSIONID" && cookie.url.contains("oa.risencn.com"))
            .expect("OA session cookie");
        assert_eq!(oa.path.as_deref(), Some("/typt"));
        assert_eq!(oa.domain, None);
        assert!(oa.secure);
        assert!(oa.http_only);
        assert_eq!(oa.url, "https://oa.risencn.com/typt");

        let tgc = cookies
            .iter()
            .find(|cookie| cookie.name == "TGC")
            .expect("domain cookie");
        assert_eq!(tgc.domain.as_deref(), Some("risencn.com"));
        assert_eq!(tgc.path.as_deref(), Some("/cas/"));
        assert_eq!(tgc.url, "https://risencn.com/cas/");
        assert_eq!(tgc.same_site.as_deref(), Some("lax"));
    }

    #[test]
    fn request_cookies_match_domain_and_path() {
        let jar = CapturingJar::new();
        let login_url = url("https://oa.risencn.com:9508/typt/login");
        let headers = vec![
            header("A=1; Path=/typt"),
            header("B=2; Path=/rsprj"),
            header("C=3; Domain=.risencn.com; Path=/"),
        ];
        let mut headers = headers.iter();
        jar.set_cookies(&mut headers, &login_url);

        let header = jar
            .cookies(&url("https://oa.risencn.com:9508/typt/home"))
            .and_then(|value| value.to_str().ok().map(str::to_string))
            .expect("request cookie header");
        assert!(header.contains("A=1"));
        assert!(header.contains("C=3"));
        assert!(!header.contains("B=2"));
    }
}
