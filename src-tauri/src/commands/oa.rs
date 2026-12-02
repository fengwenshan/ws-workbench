//! Risen OA：多账号管理 + 一键登录（CAS ticket 交给浏览器兑换）。

use std::path::PathBuf;

use serde::Serialize;
use tauri::AppHandle;

use crate::browser_ext::BrowserInfo;
use crate::oa::accounts::{self, OaAccountInput, OaAccountPublic};

#[tauri::command]
pub fn oa_accounts(app: AppHandle) -> Result<Vec<OaAccountPublic>, String> {
    Ok(accounts::public(&accounts::load(&app)?))
}

#[tauri::command]
pub fn oa_account_save(
    app: AppHandle,
    input: OaAccountInput,
) -> Result<Vec<OaAccountPublic>, String> {
    accounts::upsert(&app, &input)
}

#[tauri::command]
pub fn oa_account_delete(app: AppHandle, id: String) -> Result<Vec<OaAccountPublic>, String> {
    accounts::delete(&app, &id)
}

#[derive(Debug, Clone, Serialize)]
pub struct OaLoginResult {
    pub browser: BrowserInfo,
    pub opened: bool,
    pub open_error: Option<String>,
}

/// 用保存的账号走 CAS，拿到 ticket 后立刻交给浏览器；ticket 不落盘、不回传前端。
#[tauri::command]
pub async fn oa_login(
    app: AppHandle,
    account_id: String,
    browser_id: String,
) -> Result<OaLoginResult, String> {
    let browser = if browser_id == crate::browser_ext::DEFAULT_BROWSER_ID {
        BrowserInfo::new(
            crate::browser_ext::DEFAULT_BROWSER_ID,
            "默认浏览器",
            PathBuf::new(),
            None,
            false,
            false,
        )
    } else {
        crate::browser_ext::detect_browsers(true)
            .iter()
            .find(|browser| browser.id == browser_id)
            .cloned()
            .ok_or_else(|| format!("未检测到浏览器 {browser_id}"))?
    };
    eprintln!("[oa] 登录开始");
    let account = accounts::find(&app, &account_id).map_err(|err| {
        eprintln!("[oa] 读取账号失败: {err}");
        err
    })?;
    eprintln!("[oa] 账号已读取，开始 CAS 登录");
    let ticket = match crate::oa::login::login_ticket(&account.username, &account.password).await {
        Ok(ticket) => {
            eprintln!("[oa] CAS ticket 已获取");
            ticket
        }
        Err(err) => {
            eprintln!("[oa] CAS 登录失败: {err}");
            return Err(err);
        }
    };
    let opened = crate::browser_ext::open_url(&browser_id, &ticket);
    eprintln!("[oa] 浏览器打开: {}", if opened.is_ok() { "成功" } else { "失败" });
    if let Err(err) = accounts::mark_logged_in(&app, &account_id) {
        eprintln!("[oa] 更新上次登录时间失败: {err}");
    }
    let (opened, open_error) = match opened {
        Ok(()) => (true, None),
        Err(err) => (false, Some(err)),
    };
    Ok(OaLoginResult {
        browser,
        opened,
        open_error,
    })
}
